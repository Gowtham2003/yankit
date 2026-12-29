//! `ClipModel`: the history list exposed to QML.
//!
//! Rows are loaded in pages (`canFetchMore`/`fetchMore`), never all at once.
//! A background thread holds a `subscribe` connection to yankitd and queues
//! history events onto the Qt thread, where they patch the model in place.

#[cxx_qt::bridge]
pub mod qobject {
    unsafe extern "C++" {
        include!(<QtCore/QAbstractListModel>);
        type QAbstractListModel;

        include!("cxx-qt-lib/qmodelindex.h");
        type QModelIndex = cxx_qt_lib::QModelIndex;
        include!("cxx-qt-lib/qvariant.h");
        type QVariant = cxx_qt_lib::QVariant;
        include!("cxx-qt-lib/qstring.h");
        type QString = cxx_qt_lib::QString;
        include!("cxx-qt-lib/qhash.h");
        type QHash_i32_QByteArray = cxx_qt_lib::QHash<cxx_qt_lib::QHashPair_i32_QByteArray>;
        include!("cxx-qt-lib/qvector.h");
        type QVector_i32 = cxx_qt_lib::QVector<i32>;
    }

    #[auto_cxx_name]
    extern "RustQt" {
        #[qobject]
        #[base = QAbstractListModel]
        #[qml_element]
        #[qproperty(QString, query)]
        /// `query` is a regular expression.
        #[qproperty(bool, regex)]
        /// About the last search: why the pattern is not valid (the rows are
        /// still those of the one before), or that it was cut short.
        #[qproperty(QString, search_hint)]
        #[qproperty(QString, kind_filter)]
        #[qproperty(i32, total)]
        #[qproperty(bool, connected)]
        /// The history is encrypted and waits for its key.
        #[qproperty(bool, locked)]
        #[qproperty(QString, error_text)]
        #[qproperty(bool, start_visible)]
        /// Started to ask the questions of this template; -1 if not.
        #[qproperty(i64, start_fill)]
        /// Show only this entry; -1: all.
        #[qproperty(i64, only_id)]
        /// Message of the last failed edit / action (empty after a success).
        #[qproperty(QString, op_error)]
        #[qproperty(bool, can_undo)]
        /// "" (any), "clipboard" or "primary" (mouse selections).
        #[qproperty(QString, origin_filter)]
        /// Only entries with this tag ("": any).
        #[qproperty(QString, tag_filter)]
        /// Only this hidden group; -1: the history.
        #[qproperty(i64, group_filter)]
        #[qproperty(QString, when_filter)]
        /// Started as the manager window (`--manager`): not a `yankit toggle` target.
        #[qproperty(bool, manager)]
        /// Whether yankitd's recording is paused (kept current by events).
        #[qproperty(bool, paused)]
        /// Whether the next copy is not saved (kept current by events).
        #[qproperty(bool, skipping)]
        /// Started with `--settings`: the manager opens on its Settings page.
        #[qproperty(bool, start_settings)]
        /// Rows at the top that are pins shown above the recent entries.
        #[qproperty(i32, pin_rows)]
        /// How many pins the current view has, shown or not.
        #[qproperty(i32, pins_total)]
        /// Show all pins instead of the first few (call `reload` after a change).
        #[qproperty(bool, pins_expanded)]
        type ClipModel = super::ClipModelRust;
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        #[inherit]
        unsafe fn begin_insert_rows(self: Pin<&mut ClipModel>, parent: &QModelIndex, first: i32, last: i32);
        #[inherit]
        unsafe fn end_insert_rows(self: Pin<&mut ClipModel>);
        #[inherit]
        unsafe fn begin_remove_rows(self: Pin<&mut ClipModel>, parent: &QModelIndex, first: i32, last: i32);
        #[inherit]
        unsafe fn end_remove_rows(self: Pin<&mut ClipModel>);
        #[inherit]
        unsafe fn begin_move_rows(
            self: Pin<&mut ClipModel>,
            source_parent: &QModelIndex,
            source_first: i32,
            source_last: i32,
            destination_parent: &QModelIndex,
            destination_child: i32,
        ) -> bool;
        #[inherit]
        unsafe fn end_move_rows(self: Pin<&mut ClipModel>);
        #[inherit]
        unsafe fn begin_reset_model(self: Pin<&mut ClipModel>);
        #[inherit]
        unsafe fn end_reset_model(self: Pin<&mut ClipModel>);
        #[inherit]
        fn index(self: &ClipModel, row: i32, column: i32, parent: &QModelIndex) -> QModelIndex;
        #[inherit]
        #[qsignal]
        fn data_changed(self: Pin<&mut ClipModel>, top_left: &QModelIndex, bottom_right: &QModelIndex, roles: &QVector_i32);
    }

    #[auto_cxx_name]
    unsafe extern "RustQt" {
        #[cxx_override]
        fn data(self: &ClipModel, index: &QModelIndex, role: i32) -> QVariant;
        #[cxx_override]
        fn role_names(self: &ClipModel) -> QHash_i32_QByteArray;
        #[cxx_override]
        fn row_count(self: &ClipModel, parent: &QModelIndex) -> i32;
        #[cxx_override]
        fn can_fetch_more(self: &ClipModel, parent: &QModelIndex) -> bool;
        #[cxx_override]
        fn fetch_more(self: Pin<&mut ClipModel>, parent: &QModelIndex);
    }

    #[auto_cxx_name]
    extern "RustQt" {
        /// Connect to yankitd and start receiving live updates.
        #[qinvokable]
        fn start(self: Pin<&mut ClipModel>);
        /// Reload from the first page with the current query and filter.
        #[qinvokable]
        fn reload(self: Pin<&mut ClipModel>);
        /// Copy the entry at `row` (to the primary selection instead if `primary`).
        #[qinvokable]
        fn activate(self: Pin<&mut ClipModel>, row: i32, primary: bool) -> bool;
        /// Copy only the text of the entry at `row`. False on failure, with
        /// the message in `op_error`.
        #[qinvokable]
        fn activate_plain(self: Pin<&mut ClipModel>, row: i32) -> bool;
        /// Copy the texts of the entries in the JSON array `ids` as one new
        /// entry, oldest first. Returns what happened, or empty on failure,
        /// with the message in `op_error`.
        #[qinvokable]
        fn join(self: Pin<&mut ClipModel>, ids: &QString) -> QString;
        /// Paste the entries in the JSON array `ids` one after another, oldest
        /// first. False on failure, with the message in `op_error`.
        #[qinvokable]
        fn start_sequence(self: Pin<&mut ClipModel>, ids: &QString) -> bool;
        /// Swap the pin at `row` with the one above (`step` -1) or below (1).
        /// Returns its row afterwards, or -1 if it cannot move.
        #[qinvokable]
        fn move_pin(self: Pin<&mut ClipModel>, row: i32, step: i32) -> i32;
        #[qinvokable]
        fn toggle_pin(self: Pin<&mut ClipModel>, row: i32);
        #[qinvokable]
        fn remove(self: Pin<&mut ClipModel>, row: i32);
        /// Whether the entry at `row` needs the password.
        #[qinvokable]
        fn is_locked(self: &ClipModel, row: i32) -> bool;
        /// Full text of the entry at `row` (empty if it has none).
        #[qinvokable]
        fn full_text(self: &ClipModel, row: i32) -> QString;
        /// The text that was read in the image at `row`, if any.
        #[qinvokable]
        fn image_text(self: &ClipModel, row: i32) -> QString;
        /// What the QR codes in an image say, as a JSON list.
        #[qinvokable]
        fn image_codes(self: &ClipModel, row: i32) -> QString;
        /// `OcrStatus` as JSON, or `{"error": "..."}`.
        #[qinvokable]
        fn ocr_status(self: &ClipModel) -> QString;
        /// The entry's HTML, cleaned for Qt's rich text on a card of the color
        /// `card` ("#rrggbb"); empty if it has none, or none worth showing.
        #[qinvokable]
        fn rich_text(self: &ClipModel, row: i32, card: &QString) -> QString;
        /// Image URL (file:// or data:) for image entries, else empty.
        #[qinvokable]
        fn image_source(self: &ClipModel, row: i32) -> QString;
        /// What a drag of the entries in the JSON array `ids` offers, as a JSON
        /// object from MIME type to content; empty on failure (`op_error`).
        #[qinvokable]
        fn drag_data(self: Pin<&mut ClipModel>, ids: &QString) -> QString;
        /// Where to save entry `id`, as a proposal; empty on failure (`op_error`).
        #[qinvokable]
        fn save_path(self: Pin<&mut ClipModel>, id: i64) -> QString;
        /// Save entry `id`. Returns "", "exists" (unless `replace`) or the error.
        #[qinvokable]
        fn save_as(self: &ClipModel, id: i64, path: &QString, replace: bool) -> QString;
        /// Stored MIME types, comma-separated.
        #[qinvokable]
        fn mime_list(self: &ClipModel, row: i32) -> QString;
        /// Replace the text of the entry at `row`. Returns the edited entry's
        /// new row (-1 if the current view hides it), or -2 on failure with
        /// the message in `op_error`.
        #[qinvokable]
        fn edit(self: Pin<&mut ClipModel>, row: i32, text: &QString) -> i32;
        /// Set the note of the entry at `row` (empty: remove it). False on
        /// failure, with the message in `op_error`.
        #[qinvokable]
        fn set_note(self: Pin<&mut ClipModel>, row: i32, text: &QString) -> bool;
        /// Add a text entry, and copy it if `copy`. Returns its row like `edit`.
        #[qinvokable]
        fn add_text(self: Pin<&mut ClipModel>, text: &QString, copy: bool, as_template: bool) -> i32;
        /// `TemplateFields` of the template at `row` as JSON, or `{"error": "..."}`.
        #[qinvokable]
        fn template_fields(self: &ClipModel, row: i32) -> QString;
        /// Fill in template `id` with the answers in the JSON object `values`,
        /// and copy the result to `target` (only store it if that is empty).
        /// Returns the new entry's id, or -1 with the message in `op_error`.
        #[qinvokable]
        fn template_fill(self: Pin<&mut ClipModel>, id: i64, values: &QString, target: &QString) -> i64;
        /// Actions applicable to the entry at `row`, as a JSON array of
        /// `{"id", "name"}` objects (`JSON.parse` it in QML).
        #[qinvokable]
        fn actions(self: Pin<&mut ClipModel>, row: i32) -> QString;
        /// Run action `action_id` on the entry at `row`; false on failure,
        /// with the message in `op_error`.
        #[qinvokable]
        fn run_action(self: Pin<&mut ClipModel>, row: i32, action_id: &QString) -> bool;
        /// A `data:image/svg+xml` QR code of the entry's text, or empty if the
        /// entry has no text or it is too long for a QR code.
        #[qinvokable]
        fn qr_source(self: &ClipModel, row: i32) -> QString;

        /// Bring back what was deleted last. Returns the ids as a JSON array,
        /// or empty on failure, with the message in `op_error`.
        #[qinvokable]
        fn undo_delete(self: Pin<&mut ClipModel>) -> QString;
        /// Row of entry `id` among the loaded rows, or -1.
        #[qinvokable]
        fn row_of_id(self: &ClipModel, id: i64) -> i32;
        /// Ids of the loaded rows `from..=to` (clamped), as a JSON array.
        #[qinvokable]
        fn ids_between(self: &ClipModel, from: i32, to: i32) -> QString;
        /// The ids of the JSON array `ids` that are still loaded, as a JSON array.
        #[qinvokable]
        fn present_ids(self: &ClipModel, ids: &QString) -> QString;
        /// Delete the entries in the JSON array `ids` with one `delete` call.
        /// False on failure, with the message in `op_error`.
        #[qinvokable]
        fn delete_ids(self: Pin<&mut ClipModel>, ids: &QString) -> bool;
        /// Pin (or unpin) every entry in the JSON array `ids`.
        #[qinvokable]
        fn set_pinned_ids(self: Pin<&mut ClipModel>, ids: &QString, pinned: bool) -> bool;
        /// All tags as a JSON array of `{name, count}`, most used first.
        #[qinvokable]
        fn tags(self: &ClipModel) -> QString;
        /// The hidden groups as a JSON array of `{id, name, count}`; `null`
        /// while they need the password.
        #[qinvokable]
        fn groups(self: &ClipModel) -> QString;
        /// Tags of the loaded entries in the JSON array `ids`, as a JSON
        /// object: tag -> how many of them have it.
        #[qinvokable]
        fn tags_of(self: &ClipModel, ids: &QString) -> QString;
        /// Add or remove a tag of every entry in the JSON array `ids`. Returns
        /// the tag as stored, or empty on failure, with the message in `op_error`.
        #[qinvokable]
        fn set_tag(self: Pin<&mut ClipModel>, ids: &QString, tag: &QString, on: bool) -> QString;
        /// yankitd's `stats` as a JSON object ("{}" if unavailable); also
        /// refreshes `paused`.
        #[qinvokable]
        fn stats(self: Pin<&mut ClipModel>) -> QString;
        /// Pause or resume recording.
        #[qinvokable]
        fn pause_recording(self: Pin<&mut ClipModel>, paused: bool) -> bool;
        /// Do not save the next copy, or do so after all. False on failure (`op_error`).
        #[qinvokable]
        fn skip_next(self: Pin<&mut ClipModel>, on: bool) -> bool;
        /// Call `what` (`export`, `import`, `locks.open`…) with the JSON
        /// object `params`; a `path` may start with `~/`. The answer comes as
        /// `transfer_reply`, since it can take a while.
        #[qinvokable]
        fn transfer(self: &ClipModel, what: &QString, params: &QString);
        /// Clear the history (all of it unless `keep_pinned`).
        #[qinvokable]
        fn clear(self: Pin<&mut ClipModel>, keep_pinned: bool) -> bool;

        /// yankitd's settings as a `ConfigResult` JSON object (`{path?, config}`),
        /// or `{"error": "..."}`.
        #[qinvokable]
        fn config_get(self: Pin<&mut ClipModel>) -> QString;
        /// Send one `config.set` with the JSON object `params`
        /// (`{values, actions?}`). Returns the new `ConfigResult` as JSON, or
        /// `{"error": "..."}` with the daemon's validation message.
        #[qinvokable]
        fn config_set(self: Pin<&mut ClipModel>, params: &QString) -> QString;
        /// The look to apply, for `[ui]` in yankitd's settings (defaults if it
        /// is unreachable): `{style, palette, icons, colors}` as JSON. `dark` is
        /// the desktop's current preference.
        #[qinvokable]
        fn load_theme(self: Pin<&mut ClipModel>, dark: bool) -> QString;
        /// The row to select in a fresh list: the most recent entry, not a pin.
        #[qinvokable]
        fn first_row(self: &ClipModel) -> i32;
        /// Blur behind a rounded rectangle of the window (an empty one means
        /// the whole window). Returns whether the compositor does it.
        #[qinvokable]
        fn set_blur(self: &ClipModel, on: bool, x: i32, y: i32, w: i32, h: i32, radius: i32) -> bool;
        /// Re-read config.toml (`config.reload`); same result as `config_get`.
        #[qinvokable]
        fn config_reload(self: Pin<&mut ClipModel>) -> QString;

        /// `PasteStatus` as JSON, or `{"error": "..."}`.
        #[qinvokable]
        fn paste_status(self: &ClipModel) -> QString;
        /// Copy the entry and paste it into the focused window. Returns why it
        /// was not pasted, or empty.
        #[qinvokable]
        fn paste(self: &ClipModel, id: i64, plain: bool) -> QString;
        /// Call `encryption.<what>`: status, prepare, enable, disable, unlock.
        /// The answer comes as `encryption_reply`, since the password store
        /// may wait for its owner.
        #[qinvokable]
        fn encryption(self: &ClipModel, what: &QString, recovery_key: &QString);
        /// The key that opens the popup, as a `ShortcutResult` JSON object or
        /// `{"error": "..."}`.
        #[qinvokable]
        fn shortcut_get(self: &ClipModel, id: i64) -> QString;
        /// Set it (empty: remove it). Same result; `taken` is set with the
        /// error if another program has the key.
        #[qinvokable]
        fn shortcut_set(self: &ClipModel, id: i64, key: &QString, replace: bool) -> QString;
        /// A Qt key event as text; empty for a modifier alone.
        #[qinvokable]
        fn key_text(self: &ClipModel, key: i32, modifiers: i32) -> QString;
        /// Loaded Lua scripts as a `ScriptsResult` JSON object
        /// (`{dir?, scripts}`), or `{"error": "..."}`.
        #[qinvokable]
        fn scripts(self: &ClipModel) -> QString;
        /// Open the settings window, in a process of its own. False on
        /// failure, with the message in `op_error`.
        #[qinvokable]
        fn open_settings(self: Pin<&mut ClipModel>) -> bool;
        /// Create the folder `path` if it does not exist. Returns an error
        /// message, or empty.
        #[qinvokable]
        fn make_folder(self: &ClipModel, path: &QString) -> QString;

        /// Lua scripts were loaded, or one was turned off (`scripts_changed`).
        #[qsignal]
        fn scripts_changed(self: Pin<&mut ClipModel>);
        /// The history was unlocked, or encryption was switched.
        #[qsignal]
        fn encryption_changed(self: Pin<&mut ClipModel>);
        /// The answer to `encryption(what, …)`: the daemon's, or `{"error"}`.
        #[qsignal]
        fn encryption_reply(self: Pin<&mut ClipModel>, what: QString, reply: QString);
        /// The answer to `transfer(what, …)`: the daemon's, or `{"error", "exists"?}`.
        #[qsignal]
        fn transfer_reply(self: Pin<&mut ClipModel>, what: QString, reply: QString);
        /// Locked entries need the password again.
        #[qsignal]
        fn locks_closed(self: Pin<&mut ClipModel>);
        /// The password was given, or hidden groups changed.
        #[qsignal]
        fn groups_touched(self: Pin<&mut ClipModel>);
        /// yankitd's settings changed (`config_changed`, from any client).
        #[qsignal]
        fn config_changed(self: Pin<&mut ClipModel>);
        /// The history or recording state changed (refresh statistics).
        #[qsignal]
        fn history_touched(self: Pin<&mut ClipModel>);
        /// The key of a template was pressed: show its questions.
        #[qsignal]
        fn fill_requested(self: Pin<&mut ClipModel>, id: i64);
        /// A UI request from `yankit toggle` / `yankit show`.
        #[qsignal]
        fn toggle_requested(self: Pin<&mut ClipModel>);
        #[qsignal]
        fn show_requested(self: Pin<&mut ClipModel>);
    }

    impl cxx_qt::Threading for ClipModel {}
}

use base64::Engine;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant, QVector};
use yankit_proto::{GroupsResult, 
    SkipNextParams, AddParams, AddRep, AddResult, FileFormat, FileParams, FileResult, JoinParams, JoinResult, MovePinParams, NoteParams, PasteParams, PasteResult, PinOrder, SequenceParams, SequenceStatus, PasteStatus, ShortcutResult, Snippet, ShortcutGetParams, ShortcutSetParams,
    ActionsResult, ActivateParams, ClearParams, Client, ClientError, ConfigResult, ConfigSetParams, CountResult, EditParams, Entry,
    EntrySummary, IdParams, IdsParams, Kind, ListParams, ListResult, Notification, Origin,
    PausedResult, ReadParams, ReadResult, RpcError, RunActionParams, RunActionResult, ScriptsResult, Stats, SubscribeParams, TagParams, TagsResult, Target,
    method, normalize_tag,
};

const PAGE: u32 = 200;
/// Byte-mode capacity of a version 40 QR code at error correction level L.
const QR_MAX_BYTES: usize = 2953;

/// Role ids (Qt::UserRole + n).
mod role {
    pub const ID: i32 = 0x100;
    pub const KIND: i32 = 0x101;
    pub const PREVIEW: i32 = 0x102;
    pub const AGE: i32 = 0x103;
    pub const PINNED: i32 = 0x104;
    pub const SOURCE_URL: i32 = 0x105;
    pub const SIZE: i32 = 0x106;
    pub const THUMB: i32 = 0x107;
    pub const USES: i32 = 0x108;
    pub const ORIGIN: i32 = 0x109;
    pub const CREATED: i32 = 0x10a;
    pub const LAST_USED: i32 = 0x10b;
    pub const TAGS: i32 = 0x10c;
    pub const SECTION: i32 = 0x10d;
    pub const NOTE: i32 = 0x10e;
    pub const KEY: i32 = 0x120;
    pub const MARKUP: i32 = 0x10f;
    pub const HIDDEN: i32 = 0x121;
}

pub struct ClipModelRust {
    query: QString,
    regex: bool,
    search_hint: QString,
    kind_filter: QString,
    total: i32,
    connected: bool,
    locked: bool,
    error_text: QString,
    start_visible: bool,
    start_fill: i64,
    only_id: i64,
    op_error: QString,
    can_undo: bool,
    origin_filter: QString,
    tag_filter: QString,
    group_filter: i64,
    when_filter: QString,
    manager: bool,
    paused: bool,
    skipping: bool,
    start_settings: bool,
    pin_rows: i32,
    pins_total: i32,
    pins_expanded: bool,

    /// `[ui] pins_on_top` and `pins_shown`.
    pins_on_top: bool,
    pins_shown: u32,
    /// Entries in the current view besides the pins on top.
    recent_total: i32,
    items: Vec<EntrySummary>,
    /// Request connection used from the Qt thread (reconnected on demand).
    client: RefCell<Option<Client>>,
    /// Image sources by entry id (data: URLs are costly to rebuild).
    images: RefCell<HashMap<i64, String>>,
    started: bool,
    /// Rows are being removed: views must not fetch pages in between, as
    /// offsets and the total are only consistent again afterwards.
    removing: bool,
}

impl Default for ClipModelRust {
    fn default() -> Self {
        Self {
            query: QString::default(),
            regex: false,
            search_hint: QString::default(),
            kind_filter: QString::default(),
            total: 0,
            connected: false,
            locked: false,
            error_text: QString::default(),
            start_visible: std::env::args().any(|a| a == "--show"),
            start_fill: std::env::args().find_map(|a| a.strip_prefix("--fill=")?.parse().ok()).unwrap_or(-1),
            only_id: -1,
            op_error: QString::default(),
            can_undo: false,
            origin_filter: QString::default(),
            tag_filter: QString::default(),
            group_filter: -1,
            when_filter: QString::default(),
            manager: std::env::args().any(|a| a == "--manager" || a == "--settings"),
            paused: false,
            skipping: false,
            start_settings: std::env::args().any(|a| a == "--settings"),
            pin_rows: 0,
            pins_total: 0,
            pins_expanded: std::env::args().any(|a| a == "--manager" || a == "--settings"),
            pins_on_top: true,
            pins_shown: 5,
            recent_total: 0,
            items: Vec::new(),
            client: RefCell::new(None),
            images: RefCell::new(HashMap::new()),
            started: false,
            removing: false,
        }
    }
}

impl ClipModelRust {
    /// One RPC call on the Qt-thread connection; reconnects once if it broke.
    fn call<R: serde::de::DeserializeOwned>(&self, m: &str, params: impl serde::Serialize) -> Result<R, ClientError> {
        let params = serde_json::to_value(params).unwrap_or_default();
        let mut slot = self.client.borrow_mut();
        for attempt in 0..2 {
            if slot.is_none() {
                *slot = Some(Client::connect()?);
            }
            match slot.as_mut().expect("connected above").call(m, &params) {
                Err(ClientError::Io(e)) if attempt == 0 => {
                    tracing_warn(&format!("yankitd connection lost ({e}); reconnecting"));
                    *slot = None;
                }
                other => return other,
            }
        }
        unreachable!("second attempt always returns")
    }

    fn list_params(&self, offset: u32) -> ListParams {
        let filter = self.kind_filter.to_string();
        let query = self.query.to_string();
        ListParams {
            offset,
            limit: PAGE,
            query: (!query.trim().is_empty()).then_some(query),
            regex: self.regex,
            similar: !self.regex,
            kinds: Kind::parse(&filter).into_iter().collect(),
            pinned: (filter == "pinned").then_some(true),
            origin: self.origin(),
            tag: self.tag(),
            group: (self.group_filter >= 0).then_some(self.group_filter),
            pins_first: self.pins_in_order(),
            when: Some(self.when_filter.to_string()).filter(|w| !w.is_empty()),
            id: (self.only_id >= 0).then_some(self.only_id),
            ..Default::default()
        }
    }

    /// Whether pins are listed in their own order, not by last use.
    fn pins_in_order(&self) -> bool {
        self.pins_on_top && self.query.to_string().trim().is_empty()
    }

    /// Whether the view has pins on top and the recent entries below them.
    /// Search results are one list, most recent first.
    fn grouped(&self) -> bool {
        self.pins_in_order() && self.kind_filter.to_string() != "pinned"
    }

    /// Entries below the pins (all entries if the view is not grouped).
    fn recent_params(&self, offset: u32) -> ListParams {
        let mut p = self.list_params(offset);
        if self.grouped() {
            p.pinned = Some(false);
        }
        p
    }

    fn pin_params(&self) -> ListParams {
        let limit = if self.pins_expanded { 1000 } else { self.pins_shown };
        ListParams { limit, pinned: Some(true), ..self.list_params(0) }
    }

    fn tag(&self) -> Option<String> {
        Some(self.tag_filter.to_string()).filter(|t| !t.is_empty())
    }

    fn origin(&self) -> Option<Origin> {
        match self.origin_filter.to_string().as_str() {
            "clipboard" => Some(Origin::Clipboard),
            "primary" => Some(Origin::Primary),
            _ => None,
        }
    }

    /// Whether a new or bumped entry belongs at the top of the current view.
    fn matches_view(&self, e: &EntrySummary) -> bool {
        if !self.query.to_string().trim().is_empty() {
            return false; // search results are only refreshed by reload()
        }
        if self.group_filter >= 0 {
            return false; // it reloads when it changes
        }
        if self.when_filter.to_string() == "yesterday" || self.only_id >= 0 {
            return false; // the other choices include now
        }
        if self.origin().is_some_and(|o| o != e.origin) {
            return false;
        }
        if self.tag().is_some_and(|t| !e.tags.contains(&t)) {
            return false;
        }
        match self.kind_filter.to_string().as_str() {
            "" => true,
            "pinned" => e.pinned,
            k => Kind::parse(k) == Some(e.kind),
        }
    }

    /// Whether `e`, a row of this view, lost the pin or tag the view asks for.
    /// (Search results stay until the next search.)
    fn left_view(&self, e: &EntrySummary) -> bool {
        (self.kind_filter.to_string() == "pinned" && !e.pinned) || self.tag().is_some_and(|t| !e.tags.contains(&t))
    }

    fn row_of(&self, id: i64) -> Option<usize> {
        self.items.iter().position(|e| e.id == id)
    }
}

fn tracing_warn(msg: &str) {
    eprintln!("yankit-ui: {msg}");
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

fn age(then: i64) -> String {
    let s = (now_ms() - then).max(0) / 1000;
    match s {
        0..=9 => "now".into(),
        10..=59 => format!("{s}s"),
        60..=3599 => format!("{}m", s / 60),
        3600..=86_399 => format!("{}h", s / 3600),
        86_400..=1_209_599 => format!("{}d", s / 86_400),
        _ => format!("{}w", s / 604_800),
    }
}

fn human(n: i64) -> String {
    let n = n.max(0) as f64;
    match n {
        n if n < 1024.0 => format!("{n} B"),
        n if n < 1024.0 * 1024.0 => format!("{:.1} KB", n / 1024.0),
        n => format!("{:.1} MB", n / 1024.0 / 1024.0),
    }
}

fn json_qs(v: &impl serde::Serialize) -> QString {
    QString::from(serde_json::to_string(v).unwrap_or_default().as_str())
}

fn parse_ids(ids: &QString) -> Vec<i64> {
    serde_json::from_str(&ids.to_string()).unwrap_or_default()
}

fn qs(s: &str) -> QVariant {
    QVariant::from(&QString::from(s))
}

impl qobject::ClipModel {
    fn data(&self, index: &QModelIndex, role: i32) -> QVariant {
        let Some(e) = usize::try_from(index.row()).ok().and_then(|r| self.items.get(r)) else {
            return QVariant::default();
        };
        match role {
            role::ID => QVariant::from(&e.id),
            role::KIND => qs(if e.locked { "locked" } else { e.kind.as_str() }),
            role::PREVIEW => qs(&e.preview),
            role::MARKUP => qs(&e.snippet.as_ref().map(markup).unwrap_or_default()),
            role::AGE => qs(&age(e.last_used_at)),
            role::PINNED => QVariant::from(&e.pinned),
            role::SOURCE_URL => qs(e.source_url.as_deref().unwrap_or("")),
            role::SIZE => qs(&human(e.size_bytes)),
            role::USES => QVariant::from(&e.use_count),
            role::THUMB if e.kind == Kind::Image => qs(&self.image_for(e.id)),
            role::ORIGIN => qs(match e.origin {
                Origin::Clipboard => "clipboard",
                Origin::Primary => "primary",
            }),
            role::CREATED => QVariant::from(&(e.created_at as f64)),
            role::TAGS => qs(&e.tags.iter().map(|t| format!("#{t}")).collect::<Vec<_>>().join(" ")),
            // The unnamed group only gets a heading if it follows the pins.
            role::SECTION => qs(if e.similar { "similar" } else if self.grouped() && e.pinned { "pinned" } else { "" }),
            role::NOTE => qs(e.note.as_deref().unwrap_or("")),
            role::KEY => qs(e.key.as_deref().unwrap_or("")),
            role::HIDDEN => QVariant::from(&e.hidden),
            role::LAST_USED => QVariant::from(&(e.last_used_at as f64)),
            _ => QVariant::default(),
        }
    }

    fn role_names(&self) -> QHash<QHashPair_i32_QByteArray> {
        let mut roles = QHash::<QHashPair_i32_QByteArray>::default();
        for (id, name) in [
            (role::ID, "entryId"),
            (role::KIND, "kind"),
            (role::PREVIEW, "preview"),
            (role::AGE, "age"),
            (role::PINNED, "pinned"),
            (role::SOURCE_URL, "sourceUrl"),
            (role::SIZE, "sizeText"),
            (role::THUMB, "thumb"),
            (role::USES, "uses"),
            (role::ORIGIN, "origin"),
            (role::CREATED, "createdMs"),
            (role::LAST_USED, "lastUsedMs"),
            (role::TAGS, "tagText"),
            (role::SECTION, "section"),
            (role::NOTE, "noteText"),
            (role::KEY, "keyText"),
            (role::MARKUP, "markup"),
            (role::HIDDEN, "hiddenEntry"),
        ] {
            roles.insert(id, QByteArray::from(name));
        }
        roles
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() { 0 } else { self.items.len() as i32 }
    }

    fn can_fetch_more(&self, parent: &QModelIndex) -> bool {
        !parent.is_valid() && !self.removing && (self.items.len() as i32 - self.pin_rows) < self.recent_total
    }

    fn fetch_more(mut self: Pin<&mut Self>, _parent: &QModelIndex) {
        let params = self.recent_params((self.items.len() as i32 - self.pin_rows) as u32);
        match self.call::<ListResult>(method::LIST, params) {
            Ok(page) if !page.items.is_empty() => {
                let first = self.items.len() as i32;
                let last = first + page.items.len() as i32 - 1;
                unsafe { self.as_mut().begin_insert_rows(&QModelIndex::default(), first, last) };
                self.as_mut().rust_mut().get_mut().items.extend(page.items);
                unsafe { self.as_mut().end_insert_rows() };
                let (rows, pins) = (self.pin_rows, self.pins_total);
                self.set_counts(rows, pins, page.total as i32);
            }
            Ok(page) => {
                let (rows, pins) = (self.pin_rows, self.pins_total);
                self.set_counts(rows, pins, page.total as i32);
            }
            Err(e) => self.set_failure(&e),
        }
    }

    fn start(mut self: Pin<&mut Self>) {
        if self.started {
            return;
        }
        self.as_mut().rust_mut().get_mut().started = true;
        spawn_subscriber(self.qt_thread(), !self.manager);
        self.reload();
    }

    fn reload(mut self: Pin<&mut Self>) {
        let mut result = self.call::<ListResult>(method::LIST, self.recent_params(0));
        let mut pins = ListResult { total: 0, items: Vec::new(), incomplete: false };
        if self.grouped() && result.is_ok() {
            match self.call::<ListResult>(method::LIST, self.pin_params()) {
                Ok(p) => pins = p,
                Err(e) => result = Err(e),
            }
            // Pinned between the two calls.
            if let Ok(recent) = &mut result {
                recent.items.retain(|e| pins.items.iter().all(|p| p.id != e.id));
            }
        }
        if let Err(ClientError::Rpc(e)) = &result
            && e.code == yankit_proto::RpcError::BAD_PATTERN
        {
            // Still being typed: keep what is there.
            self.as_mut().set_search_hint(QString::from(e.message.as_str()));
            return;
        }
        if self.group_filter >= 0 && matches!(&result, Err(ClientError::Rpc(_))) {
            // The group was removed, or the password is needed again.
            self.as_mut().set_group_filter(-1);
            self.reload();
            return;
        }
        let incomplete = result.as_ref().is_ok_and(|r| r.incomplete);
        let similar = result.as_ref().map_or(0, |r| r.items.iter().filter(|e| e.similar).count());
        let hint = match &result {
            Ok(_) if incomplete => "older entries not searched".into(),
            Ok(r) if similar > 0 && similar == r.items.len() => "no exact match".into(),
            Ok(r) if similar > 0 => format!("{} exact", r.items.len() - similar),
            _ => String::new(),
        };
        self.as_mut().set_search_hint(QString::from(hint.as_str()));
        unsafe { self.as_mut().begin_reset_model() };
        match result {
            Ok(page) => {
                let (pin_rows, recent_total) = (pins.items.len() as i32, page.total as i32);
                let mut items = pins.items;
                items.extend(page.items);
                {
                    // Before the views ask whether there is more to fetch.
                    let mut this = self.as_mut().rust_mut();
                    let this = this.as_mut().get_mut();
                    this.items = items;
                    this.recent_total = recent_total;
                }
                self.as_mut().set_pin_rows(pin_rows);
                unsafe { self.as_mut().end_reset_model() };
                self.as_mut().set_counts(pin_rows, pins.total as i32, recent_total);
                self.as_mut().set_connected(true);
                self.as_mut().set_locked(false);
                self.as_mut().set_error_text(QString::default());
            }
            Err(e) => {
                self.as_mut().rust_mut().get_mut().items.clear();
                unsafe { self.as_mut().end_reset_model() };
                self.as_mut().set_counts(0, 0, 0);
                self.set_failure(&e);
            }
        }
    }

    fn set_counts(mut self: Pin<&mut Self>, pin_rows: i32, pins_total: i32, recent_total: i32) {
        self.as_mut().rust_mut().get_mut().recent_total = recent_total;
        self.as_mut().set_pin_rows(pin_rows);
        self.as_mut().set_pins_total(pins_total);
        self.set_total(pins_total + recent_total);
    }

    /// The row to select in a fresh list: the most recent entry, not a pin.
    fn first_row(&self) -> i32 {
        match self.items.len() as i32 {
            0 => -1,
            n if self.pin_rows < n => self.pin_rows,
            _ => 0,
        }
    }

    fn set_failure(mut self: Pin<&mut Self>, e: &ClientError) {
        let connected = !matches!(e, ClientError::Connect(..) | ClientError::Io(_));
        self.as_mut().set_connected(connected);
        self.as_mut().set_locked(matches!(e, ClientError::Rpc(e) if e.code == yankit_proto::RpcError::LOCKED));
        let text = match e {
            ClientError::Connect(..) => "yankitd is not running. Start it with: yankitd &".to_owned(),
            ClientError::Rpc(e) if e.code == yankit_proto::RpcError::LOCKED => "It opens by itself once your password store is unlocked. New copies are kept until then.".to_owned(),
            e => e.to_string(),
        };
        self.set_error_text(QString::from(text.as_str()));
    }

    fn activate(self: Pin<&mut Self>, row: i32, primary: bool) -> bool {
        let Some(id) = self.id_at(row) else { return false };
        let target = if primary { Target::Primary } else { Target::Clipboard };
        match self.call::<EntrySummary>(method::ACTIVATE, ActivateParams { id, target, plain: false, file: None }) {
            Ok(_) => true,
            Err(e) => {
                self.set_failure(&e);
                false
            }
        }
    }

    fn activate_plain(self: Pin<&mut Self>, row: i32) -> bool {
        let Some(id) = self.id_at(row) else { return false };
        let r = self.call::<EntrySummary>(method::ACTIVATE, ActivateParams { id, target: Target::Clipboard, plain: true, file: None });
        self.op_result(r).is_some()
    }

    fn join(self: Pin<&mut Self>, ids: &QString) -> QString {
        let p = JoinParams { ids: parse_ids(ids), separator: None, oldest_first: true, copy: true };
        let r = self.call::<JoinResult>(method::JOIN, p);
        let Some(r) = self.op_result(r) else { return QString::default() };
        let mut text = format!("Copied {} entries as one, oldest first", r.joined);
        if r.skipped > 0 {
            text += &format!(" ({} without text left out)", r.skipped);
        }
        QString::from(text.as_str())
    }

    fn start_sequence(self: Pin<&mut Self>, ids: &QString) -> bool {
        let p = SequenceParams { ids: parse_ids(ids), oldest_first: true };
        let r = self.call::<SequenceStatus>(method::SEQUENCE_START, p);
        self.op_result(r).is_some()
    }

    fn move_pin(mut self: Pin<&mut Self>, row: i32, step: i32) -> i32 {
        let pin = |row: i32| usize::try_from(row).ok().and_then(|r| self.items.get(r)).filter(|e| e.pinned).map(|e| e.id);
        let (Some(id), Some(to)) = (pin(row), pin(row + step)) else { return -1 };
        if !self.pins_in_order() || self.grouped() && row.max(row + step) >= self.pin_rows {
            return -1;
        }
        let r = self.call::<PinOrder>(method::PIN_MOVE, MovePinParams { id, to });
        let Some(PinOrder { ids }) = self.as_mut().op_result(r) else { return -1 };
        self.as_mut().order_pins(&ids);
        self.row_of(id).map_or(-1, |r| r as i32)
    }

    /// Put the pins that are loaded into the order of `ids`, which has all pins.
    fn order_pins(mut self: Pin<&mut Self>, ids: &[i64]) {
        if !self.pins_in_order() {
            return;
        }
        let (shown, all) = if self.grouped() {
            (self.pin_rows as usize, self.pins_total as usize)
        } else {
            let pins = self.items.iter().take_while(|e| e.pinned).count();
            (pins, if pins < self.items.len() { pins } else { self.recent_total as usize })
        };
        let here: HashSet<i64> = self.items[..shown].iter().map(|e| e.id).collect();
        if shown < all && !ids.iter().take(shown).all(|id| here.contains(id)) {
            self.reload(); // another pin moved into view
            return;
        }
        for (at, id) in ids.iter().filter(|id| here.contains(id)).enumerate() {
            let Some(row) = self.row_of(*id).filter(|r| *r > at) else { continue };
            let root = QModelIndex::default();
            let (r, d) = (row as i32, at as i32);
            if !unsafe { self.as_mut().begin_move_rows(&root, r, r, &root, d) } {
                continue;
            }
            {
                let mut this = self.as_mut().rust_mut();
                let items = &mut this.as_mut().get_mut().items;
                let entry = items.remove(row);
                items.insert(at, entry);
            }
            unsafe { self.as_mut().end_move_rows() };
        }
    }

    fn toggle_pin(mut self: Pin<&mut Self>, row: i32) {
        let Some(e) = usize::try_from(row).ok().and_then(|r| self.items.get(r)) else { return };
        let m = if e.pinned { method::UNPIN } else { method::PIN };
        let id = e.id;
        // The daemon's entry_updated event updates the row.
        if let Err(e) = self.call::<EntrySummary>(m, IdParams { id }) {
            self.as_mut().set_failure(&e);
        }
    }

    fn remove(mut self: Pin<&mut Self>, row: i32) {
        let Some(id) = self.id_at(row) else { return };
        // Removed here, not on the entries_removed event (see delete_ids).
        match self.call::<CountResult>(method::DELETE, IdsParams { ids: vec![id] }) {
            Ok(r) => {
                self.as_mut().set_can_undo(r.undo);
                self.remove_ids(&HashSet::from([id]));
            }
            Err(e) => self.as_mut().set_failure(&e),
        }
    }

    fn is_locked(&self, row: i32) -> bool {
        usize::try_from(row).ok().and_then(|r| self.items.get(r)).is_some_and(|e| e.locked)
    }

    fn full_text(&self, row: i32) -> QString {
        let Some(id) = self.id_at(row) else { return QString::default() };
        match self.call::<Entry>(method::GET, IdParams { id }) {
            Ok(e) => QString::from(e.text.unwrap_or_default().as_str()),
            Err(_) => QString::default(),
        }
    }

    fn image_codes(&self, row: i32) -> QString {
        let codes = self.id_at(row).and_then(|id| Some(self.call::<Entry>(method::GET, IdParams { id }).ok()?.codes));
        json_qs(&codes.unwrap_or_default())
    }

    fn image_text(&self, row: i32) -> QString {
        let text = self.id_at(row).and_then(|id| self.call::<Entry>(method::GET, IdParams { id }).ok()?.image_text);
        QString::from(text.unwrap_or_default().as_str())
    }

    fn ocr_status(&self) -> QString {
        match self.call::<yankit_proto::OcrStatus>(method::OCR_STATUS, serde_json::json!({})) {
            Ok(s) => json_qs(&s),
            Err(e) => json_qs(&serde_json::json!({ "error": e.to_string() })),
        }
    }

    fn rich_text(&self, row: i32, card: &QString) -> QString {
        let html = (|| {
            let id = self.id_at(row)?;
            let r: ReadResult = self.call(method::READ, ReadParams { id, mime: "text/html".into() }).ok()?;
            let data = match (r.path, r.base64) {
                (Some(path), _) if std::fs::metadata(&path).ok()?.len() > crate::rich::MAX_HTML as u64 => return None,
                (Some(path), _) => std::fs::read(path).ok()?,
                (None, b64) => base64::engine::general_purpose::STANDARD.decode(b64?).ok()?,
            };
            if data.len() > crate::rich::MAX_HTML {
                return None;
            }
            crate::rich::clean(&crate::rich::decode(&data), &card.to_string())
        })();
        QString::from(html.unwrap_or_default().as_str())
    }

    fn image_source(&self, row: i32) -> QString {
        match usize::try_from(row).ok().and_then(|r| self.items.get(r)) {
            Some(e) if e.kind == Kind::Image => QString::from(self.image_for(e.id).as_str()),
            _ => QString::default(),
        }
    }

    fn drag_data(mut self: Pin<&mut Self>, ids: &QString) -> QString {
        let ids: Vec<i64> = serde_json::from_str(&ids.to_string()).unwrap_or_default();
        let r = self.offered(&ids);
        self.as_mut().op_result(r).map(|d| json_qs(&d)).unwrap_or_default()
    }

    fn save_path(mut self: Pin<&mut Self>, id: i64) -> QString {
        let r = self.call::<FileResult>(method::FILE, FileParams { id, format: None });
        let Some(r) = self.as_mut().op_result(r) else { return QString::default() };
        let name = r.path.rsplit('/').next().unwrap_or_default();
        QString::from(format!("{}/{name}", downloads()).as_str())
    }

    fn save_as(&self, id: i64, path: &QString, replace: bool) -> QString {
        let path = untilde(&path.to_string());
        if !path.is_absolute() {
            return QString::from("Give the whole path, from / or ~/");
        }
        if !replace && path.exists() {
            return QString::from("exists");
        }
        let r = Client::connect().map_err(|e| e.to_string()).and_then(|mut c| yankit_proto::save_as(&mut c, id, &path, replace));
        QString::from(r.err().unwrap_or_default().as_str())
    }

    /// Text and formatting as they are; images, and what file entries name, as files.
    fn offered(&self, ids: &[i64]) -> Result<std::collections::BTreeMap<&'static str, String>, ClientError> {
        let (mut texts, mut files, mut html) = (Vec::new(), Vec::new(), None);
        for &id in ids {
            let e: Entry = self.call(method::GET, IdParams { id })?;
            match e.summary.kind {
                Kind::Image => {
                    let r: FileResult = self.call(method::FILE, FileParams { id, format: None })?;
                    files.push(r.uri);
                }
                Kind::Files => {
                    if let Some(list) = self.content_of(id, "text/uri-list")? {
                        let list = String::from_utf8_lossy(&list).into_owned();
                        files.extend(list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')).map(str::to_owned));
                    }
                }
                _ => {
                    if ids.len() == 1 && e.mimes.iter().any(|m| m == "text/html") {
                        html = self.content_of(id, "text/html")?.map(|d| crate::rich::decode(&d));
                    }
                    texts.push(match e.text {
                        Some(text) => text,
                        None => {
                            let format = Some(FileFormat::Txt);
                            let r: FileResult = self.call(method::FILE, FileParams { id, format })?;
                            String::from_utf8_lossy(&std::fs::read(r.path)?).into_owned()
                        }
                    });
                }
            }
        }
        let mut out = std::collections::BTreeMap::new();
        if !files.is_empty() {
            out.insert("text/uri-list", files.join("\r\n") + "\r\n");
        }
        if !texts.is_empty() {
            out.insert("text/plain", texts.join("\n"));
        }
        if let Some(html) = html {
            out.insert("text/html", html);
        }
        Ok(out)
    }

    /// One representation of an entry.
    fn content_of(&self, id: i64, mime: &str) -> Result<Option<Vec<u8>>, ClientError> {
        let r: ReadResult = self.call(method::READ, ReadParams { id, mime: mime.into() })?;
        Ok(match (r.path, r.base64) {
            (Some(path), _) => Some(std::fs::read(path)?),
            (None, Some(b64)) => base64::engine::general_purpose::STANDARD.decode(b64).ok(),
            _ => None,
        })
    }

    fn mime_list(&self, row: i32) -> QString {
        let Some(id) = self.id_at(row) else { return QString::default() };
        match self.call::<Entry>(method::GET, IdParams { id }) {
            Ok(e) => QString::from(e.mimes.join(", ").as_str()),
            Err(_) => QString::default(),
        }
    }

    fn set_note(mut self: Pin<&mut Self>, row: i32, text: &QString) -> bool {
        let Some(id) = self.id_at(row) else { return false };
        let r = self.call::<EntrySummary>(method::NOTE, NoteParams { id, text: text.to_string() });
        // The daemon's entry_updated event updates the row.
        self.as_mut().op_result(r).is_some()
    }

    fn template_fields(&self, row: i32) -> QString {
        let Some(id) = self.id_at(row) else { return QString::from("{}") };
        match self.call::<yankit_proto::TemplateFields>(method::TEMPLATE_FIELDS, IdParams { id }) {
            Ok(f) => json_qs(&f),
            Err(e) => json_qs(&serde_json::json!({ "error": e.to_string() })),
        }
    }

    fn template_fill(self: Pin<&mut Self>, id: i64, values: &QString, target: &QString) -> i64 {
        let target = match target.to_string().as_str() {
            "clipboard" => Some(Target::Clipboard),
            "primary" => Some(Target::Primary),
            _ => None,
        };
        let values = serde_json::from_str(&values.to_string()).unwrap_or_default();
        let r = self.call::<EntrySummary>(method::TEMPLATE_FILL, yankit_proto::FillParams { id, values, target });
        self.op_result(r).map_or(-1, |e| e.id)
    }

    fn add_text(mut self: Pin<&mut Self>, text: &QString, copy: bool, as_template: bool) -> i32 {
        let tags = if as_template { vec!["template".to_owned()] } else { Vec::new() };
        let rep = AddRep { mime: "text/plain".into(), text: Some(text.to_string()), ..Default::default() };
        match self.call::<AddResult>(method::ADD, AddParams { reps: vec![rep], copy, tags, ..Default::default() }) {
            Ok(r) => {
                self.as_mut().set_op_error(QString::default());
                self.as_mut().reload();
                self.row_of_id(r.entry.id)
            }
            Err(e) => {
                self.set_op_error(QString::from(e.to_string().as_str()));
                -2
            }
        }
    }

    fn edit(mut self: Pin<&mut Self>, row: i32, text: &QString) -> i32 {
        let Some(id) = self.id_at(row) else { return -2 };
        match self.call::<EntrySummary>(method::EDIT, EditParams { id, text: text.to_string() }) {
            Ok(entry) => {
                self.as_mut().set_op_error(QString::default());
                // The old row goes away and the new entry moves to the top;
                // reloading keeps rows and the total consistent. Events for
                // this edit that are still queued then find the rows current.
                self.as_mut().reload();
                self.row_of(entry.id).map_or(-1, |r| r as i32)
            }
            Err(e) => {
                self.set_op_error(QString::from(e.to_string().as_str()));
                -2
            }
        }
    }

    fn actions(mut self: Pin<&mut Self>, row: i32) -> QString {
        let Some(id) = self.id_at(row) else { return QString::from("[]") };
        match self.call::<ActionsResult>(method::ACTIONS, IdParams { id }) {
            Ok(r) => {
                let list: Vec<_> =
                    r.actions.iter().map(|a| serde_json::json!({ "id": a.id, "name": a.name })).collect();
                QString::from(serde_json::Value::from(list).to_string().as_str())
            }
            Err(e) => {
                self.as_mut().set_op_error(QString::from(e.to_string().as_str()));
                QString::from("[]")
            }
        }
    }

    fn run_action(self: Pin<&mut Self>, row: i32, action_id: &QString) -> bool {
        let Some(id) = self.id_at(row) else { return false };
        let params = RunActionParams { id, action: action_id.to_string() };
        match self.call::<RunActionResult>(method::RUN_ACTION, params) {
            Ok(_) => {
                self.set_op_error(QString::default());
                true
            }
            Err(e) => {
                self.set_op_error(QString::from(e.to_string().as_str()));
                false
            }
        }
    }

    fn qr_source(&self, row: i32) -> QString {
        let id = match usize::try_from(row).ok().and_then(|r| self.items.get(r)) {
            Some(e) if e.kind != Kind::Image => e.id,
            _ => return QString::default(),
        };
        let text = match self.call::<Entry>(method::GET, IdParams { id }) {
            Ok(Entry { text: Some(t), .. }) if !t.is_empty() && t.len() <= QR_MAX_BYTES => t,
            _ => return QString::default(),
        };
        QString::from(qr_data_url(&text).unwrap_or_default().as_str())
    }

    fn id_at(&self, row: i32) -> Option<i64> {
        usize::try_from(row).ok().and_then(|r| self.items.get(r)).map(|e| e.id)
    }

    fn image_for(&self, id: i64) -> String {
        if let Some(src) = self.images.borrow().get(&id) {
            return src.clone();
        }
        let src = (|| {
            let entry: Entry = self.call(method::GET, IdParams { id }).ok()?;
            let mime = entry.mimes.into_iter().find(|m| m.starts_with("image/"))?;
            let r: ReadResult = self.call(method::READ, ReadParams { id, mime: mime.clone() }).ok()?;
            match (r.path, r.base64) {
                (Some(path), _) => Some(format!("file://{path}")),
                (None, Some(b64)) => Some(format!("data:{mime};base64,{b64}")),
                _ => None,
            }
        })()
        .unwrap_or_default();
        let mut cache = self.images.borrow_mut();
        if cache.len() > 256 {
            cache.clear();
        }
        cache.insert(id, src.clone());
        src
    }

    // ------------------------------------------------------------ live updates

    fn on_notification(mut self: Pin<&mut Self>, n: Notification) {
        match n.method.as_str() {
            "entry_added" | "entry_updated" => {
                let Ok(entry) = serde_json::from_value::<EntrySummary>(n.params["entry"].clone()) else { return };
                self.as_mut().upsert(entry, n.method == "entry_added");
                self.history_touched();
            }
            "entries_removed" => {
                let ids: Vec<i64> = serde_json::from_value(n.params["ids"].clone()).unwrap_or_default();
                {
                    let mut images = self.images.borrow_mut();
                    for id in &ids {
                        images.remove(id);
                    }
                }
                self.as_mut().remove_ids(&ids.into_iter().collect());
                self.history_touched();
            }
            "pins_reordered" => {
                if let Ok(PinOrder { ids }) = serde_json::from_value(n.params) {
                    self.order_pins(&ids);
                }
            }
            "history_changed" => {
                self.images.borrow_mut().clear();
                self.as_mut().reload();
                self.history_touched();
            }
            "encryption_changed" => {
                self.images.borrow_mut().clear();
                self.as_mut().reload();
                self.as_mut().history_touched();
                self.encryption_changed();
            }
            "paused_changed" => {
                if let Some(p) = n.params["paused"].as_bool() {
                    self.as_mut().set_paused(p);
                }
                self.history_touched();
            }
            "skip_next_changed" => self.set_skipping(n.params["active"].as_bool().unwrap_or(false)),
            "locks_changed" if n.params["open"] == false => {
                self.images.borrow_mut().clear();
                if self.group_filter >= 0 {
                    self.as_mut().set_group_filter(-1);
                    self.as_mut().reload();
                }
                self.as_mut().locks_closed();
                self.groups_touched();
            }
            "locks_changed" => self.groups_touched(),
            "groups_changed" => {
                if self.group_filter >= 0 {
                    self.as_mut().reload();
                }
                self.groups_touched();
            }
            "config_changed" => self.config_changed(),
            "scripts_changed" => self.scripts_changed(),
            "ui_toggle" => self.toggle_requested(),
            "ui_show" => self.show_requested(),
            "ui_fill" => self.fill_requested(n.params["id"].as_i64().unwrap_or(-1)),
            _ => {}
        }
    }

    /// Apply a new or changed entry: rows that became most recent move to the
    /// top (below the pins), pins keep their place.
    fn upsert(mut self: Pin<&mut Self>, mut entry: EntrySummary, is_new: bool) {
        if entry.locked {
            self.images.borrow_mut().remove(&entry.id);
        }
        let belongs = self.matches_view(&entry);
        let grouped = self.grouped();
        let top = if grouped { self.pin_rows as usize } else { 0 };
        let fixed = entry.pinned && self.pins_in_order();
        match self.row_of(entry.id) {
            Some(row) => {
                let old = &self.items[row];
                if entry.locked == old.locked {
                    entry.snippet = old.snippet.clone(); // events do not know the search
                }
                entry.similar = old.similar;
                let moved_up = entry.last_used_at > old.last_used_at;
                if !belongs && self.left_view(&entry) {
                    self.as_mut().remove_ids(&HashSet::from([entry.id]));
                } else if grouped && entry.pinned != old.pinned {
                    self.as_mut().change_group(row, entry);
                } else if moved_up && belongs && !fixed && row > top {
                    self.as_mut().remove_row(row);
                    self.as_mut().insert_row(top, entry);
                } else {
                    self.as_mut().rust_mut().get_mut().items[row] = entry;
                    self.row_changed(row);
                }
            }
            None if !belongs => {}
            // Pinned, unpinned or tagged just now: only a reload knows its place.
            None if fixed || (!is_new && self.items.get(top).is_none_or(|t| entry.last_used_at < t.last_used_at)) => {
                self.as_mut().reload();
            }
            None => {
                // An updated entry that was not loaded yet also moved to the top
                // in the store, so page offsets stay consistent either way.
                self.as_mut().insert_row(top, entry);
                if is_new {
                    let (rows, pins, recent) = (self.pin_rows, self.pins_total, self.recent_total);
                    self.as_mut().set_counts(rows, pins, recent + 1);
                }
            }
        }
    }

    /// Move `row`, just pinned or unpinned, between the pins and the rest.
    fn change_group(mut self: Pin<&mut Self>, row: usize, entry: EntrySummary) {
        let (pins, len) = (self.pin_rows as usize, self.items.len());
        let step = if entry.pinned { 1 } else { -1 };
        // Where it goes, counted before the move; `None` = not loaded yet.
        let dest = if entry.pinned {
            Some(pins) // visible even if there are more pins than are shown
        } else {
            let older = self.items[pins..].iter().position(|e| e.last_used_at < entry.last_used_at);
            let all_loaded = (len - pins) as i32 >= self.recent_total;
            older.map(|i| pins + i).or(all_loaded.then_some(len))
        };
        self.as_mut().rust_mut().get_mut().removing = true; // counts are off until the end
        match dest {
            Some(dest) => {
                // Qt refuses a move to the same place.
                let root = QModelIndex::default();
                let (r, d) = (row as i32, dest as i32);
                let moves = d != r && d != r + 1 && unsafe { self.as_mut().begin_move_rows(&root, r, r, &root, d) };
                let at = if dest > row { dest - 1 } else { dest };
                {
                    let mut this = self.as_mut().rust_mut();
                    let items = &mut this.as_mut().get_mut().items;
                    items.remove(row);
                    items.insert(at, entry);
                }
                if moves {
                    unsafe { self.as_mut().end_move_rows() };
                }
                self.as_mut().row_changed(at);
            }
            None => self.as_mut().remove_row(row),
        }
        self.as_mut().rust_mut().get_mut().removing = false;
        let (rows, total, recent) = (self.pin_rows + step, self.pins_total + step, self.recent_total - step);
        self.set_counts(rows, total, recent);
    }

    fn row_changed(self: Pin<&mut Self>, row: usize) {
        let idx = self.index(row as i32, 0, &QModelIndex::default());
        self.data_changed(&idx, &idx, &QVector::<i32>::default());
    }

    fn insert_row(mut self: Pin<&mut Self>, row: usize, entry: EntrySummary) {
        unsafe { self.as_mut().begin_insert_rows(&QModelIndex::default(), row as i32, row as i32) };
        self.as_mut().rust_mut().get_mut().items.insert(row, entry);
        unsafe { self.as_mut().end_insert_rows() };
    }

    fn remove_row(mut self: Pin<&mut Self>, row: usize) {
        unsafe { self.as_mut().begin_remove_rows(&QModelIndex::default(), row as i32, row as i32) };
        self.as_mut().rust_mut().get_mut().items.remove(row);
        unsafe { self.as_mut().end_remove_rows() };
    }

    /// Remove the loaded rows whose ids are in `ids`, in contiguous runs.
    fn remove_ids(mut self: Pin<&mut Self>, ids: &HashSet<i64>) {
        if ids.is_empty() {
            return;
        }
        let mut removed = 0;
        let pins = self.items.iter().take(self.pin_rows as usize).filter(|e| ids.contains(&e.id)).count() as i32;
        self.as_mut().rust_mut().get_mut().removing = true;
        let mut row = self.items.len();
        while row > 0 {
            if !ids.contains(&self.items[row - 1].id) {
                row -= 1;
                continue;
            }
            let end = row; // exclusive
            while row > 0 && ids.contains(&self.items[row - 1].id) {
                row -= 1;
            }
            unsafe { self.as_mut().begin_remove_rows(&QModelIndex::default(), row as i32, end as i32 - 1) };
            self.as_mut().rust_mut().get_mut().items.drain(row..end);
            unsafe { self.as_mut().end_remove_rows() };
            removed += end - row;
        }
        self.as_mut().rust_mut().get_mut().removing = false;
        if removed > 0 {
            let (rows, total) = (self.pin_rows - pins, self.pins_total - pins);
            let recent = (self.recent_total - (removed as i32 - pins)).max(0);
            self.as_mut().set_counts(rows, total, recent);
            // Views fetch more when scrolled to the end; refill a short list here.
            if self.items.len() < PAGE as usize && self.can_fetch_more(&QModelIndex::default()) {
                self.fetch_more(&QModelIndex::default());
            }
        }
    }

    fn row_of_id(&self, id: i64) -> i32 {
        self.row_of(id).map_or(-1, |r| r as i32)
    }

    fn ids_between(&self, from: i32, to: i32) -> QString {
        let (a, b) = (from.min(to).max(0) as usize, from.max(to).max(0) as usize);
        let ids: Vec<i64> = self.items.iter().skip(a).take((b + 1).saturating_sub(a)).map(|e| e.id).collect();
        json_qs(&ids)
    }

    fn present_ids(&self, ids: &QString) -> QString {
        let wanted: HashSet<i64> = parse_ids(ids).into_iter().collect();
        let ids: Vec<i64> = self.items.iter().map(|e| e.id).filter(|id| wanted.contains(id)).collect();
        json_qs(&ids)
    }

    /// Record the outcome of a management call in `op_error`.
    fn op_result<T>(mut self: Pin<&mut Self>, r: Result<T, ClientError>) -> Option<T> {
        match r {
            Ok(v) => {
                self.set_op_error(QString::default());
                Some(v)
            }
            Err(e) => {
                if matches!(e, ClientError::Connect(..) | ClientError::Io(_)) {
                    self.as_mut().set_failure(&e);
                }
                self.set_op_error(QString::from(e.to_string().as_str()));
                None
            }
        }
    }

    fn delete_ids(mut self: Pin<&mut Self>, ids: &QString) -> bool {
        let ids = parse_ids(ids);
        if ids.is_empty() {
            return true;
        }
        let r = self.call::<CountResult>(method::DELETE, IdsParams { ids: ids.clone() });
        let Some(r) = self.as_mut().op_result(r) else { return false };
        self.as_mut().set_can_undo(r.undo);
        // Remove the rows now rather than on the entries_removed event: a page
        // fetched in between would already miss them and the total would be
        // counted down twice. The event then finds nothing left to remove.
        self.remove_ids(&ids.into_iter().collect());
        true
    }

    fn undo_delete(mut self: Pin<&mut Self>) -> QString {
        self.as_mut().set_can_undo(false);
        let r = self.call::<yankit_proto::UndoResult>(method::UNDO, serde_json::json!({}));
        let Some(r) = self.as_mut().op_result(r) else { return QString::default() };
        self.reload();
        json_qs(&r.ids)
    }

    fn set_pinned_ids(self: Pin<&mut Self>, ids: &QString, pinned: bool) -> bool {
        let m = if pinned { method::PIN } else { method::UNPIN };
        let ids = parse_ids(ids);
        if ids.is_empty() {
            return true;
        }
        // One call for all of them; entry_updated events update the rows.
        let r = match self.call::<serde_json::Value>(m, IdsParams { ids: ids.clone() }) {
            // An older yankitd only takes `{id}`: one call per entry.
            Err(ClientError::Rpc(e)) if e.code == RpcError::INVALID_PARAMS => {
                let mut r = Ok(serde_json::Value::Null);
                for id in ids {
                    r = self.call::<serde_json::Value>(m, IdParams { id });
                    if r.is_err() {
                        break;
                    }
                }
                r
            }
            r => r,
        };
        self.op_result(r).is_some()
    }

    fn tags(&self) -> QString {
        json_qs(&self.call::<TagsResult>(method::TAGS, serde_json::json!({})).unwrap_or_default().tags)
    }

    fn groups(&self) -> QString {
        match self.call::<GroupsResult>(method::GROUPS, serde_json::json!({})) {
            Ok(r) => json_qs(&r.groups),
            Err(_) => QString::from("null"),
        }
    }

    fn tags_of(&self, ids: &QString) -> QString {
        let ids: HashSet<i64> = parse_ids(ids).into_iter().collect();
        let mut counts = std::collections::BTreeMap::<&str, u32>::new();
        for tag in self.items.iter().filter(|e| ids.contains(&e.id)).flat_map(|e| &e.tags) {
            *counts.entry(tag).or_default() += 1;
        }
        json_qs(&counts)
    }

    fn set_tag(self: Pin<&mut Self>, ids: &QString, tag: &QString, on: bool) -> QString {
        let tag = tag.to_string();
        let m = if on { method::TAG } else { method::UNTAG };
        let r = self.call::<CountResult>(m, TagParams { ids: parse_ids(ids), tag: tag.clone() });
        match self.op_result(r) {
            Some(_) => QString::from(normalize_tag(&tag).unwrap_or_default().as_str()),
            None => QString::default(),
        }
    }

    fn stats(mut self: Pin<&mut Self>) -> QString {
        match self.call::<Stats>(method::STATS, serde_json::json!({})) {
            Ok(st) => {
                self.as_mut().set_paused(st.paused);
                self.as_mut().set_skipping(st.skip_next);
                json_qs(&st)
            }
            Err(_) => QString::from("{}"),
        }
    }

    fn skip_next(mut self: Pin<&mut Self>, on: bool) -> bool {
        let r = self.call::<serde_json::Value>(method::SKIP_NEXT, SkipNextParams { cancel: !on, ..Default::default() });
        let ok = self.as_mut().op_result(r).is_some();
        if ok {
            self.set_skipping(on);
        }
        ok
    }

    fn pause_recording(mut self: Pin<&mut Self>, paused: bool) -> bool {
        let m = if paused { method::PAUSE } else { method::RESUME };
        let r = self.call::<PausedResult>(m, serde_json::json!({}));
        match self.as_mut().op_result(r) {
            Some(p) => {
                self.set_paused(p.paused);
                true
            }
            None => false,
        }
    }

    fn transfer(&self, what: &QString, params: &QString) {
        let (qt, what, params) = (self.qt_thread(), what.to_string(), params.to_string());
        std::thread::spawn(move || {
            let mut params: serde_json::Value = serde_json::from_str(&params).unwrap_or_default();
            if let Some(path) = params["path"].as_str() {
                params["path"] = untilde(path).to_string_lossy().into();
            }
            let reply = match Client::connect().and_then(|mut c| c.call::<serde_json::Value>(&what, params)) {
                Ok(v) => v,
                Err(ClientError::Rpc(e)) => {
                    serde_json::json!({ "error": e.message, "exists": e.code == yankit_proto::RpcError::FILE_EXISTS })
                }
                Err(e) => serde_json::json!({ "error": e.to_string() }),
            };
            let _ = qt.queue(move |m| m.transfer_reply(QString::from(what.as_str()), json_qs(&reply)));
        });
    }

    fn clear(mut self: Pin<&mut Self>, keep_pinned: bool) -> bool {
        let r = self.call::<CountResult>(method::CLEAR, ClearParams { keep_pinned });
        let Some(r) = self.as_mut().op_result(r) else { return false };
        self.as_mut().set_can_undo(r.undo);
        // Rows not loaded yet were removed too; start over for a correct total.
        self.as_mut().images.borrow_mut().clear();
        self.reload();
        true
    }

    fn set_blur(&self, on: bool, x: i32, y: i32, w: i32, h: i32, radius: i32) -> bool {
        yankit_set_blur(on, x, y, w, h, radius)
    }

    fn load_theme(mut self: Pin<&mut Self>, dark: bool) -> QString {
        let ui = self
            .call::<ConfigResult>(method::CONFIG_GET, serde_json::json!({}))
            .map(|r| r.config["ui"].clone())
            .unwrap_or_default();
        if let (Some(on_top), Some(shown)) = (ui["pins_on_top"].as_bool(), ui["pins_shown"].as_u64()) {
            let shown = shown.min(1000) as u32;
            if (on_top, shown) != (self.pins_on_top, self.pins_shown) {
                let mut this = self.as_mut().rust_mut();
                let this = this.as_mut().get_mut();
                (this.pins_on_top, this.pins_shown) = (on_top, shown);
                if this.started {
                    self.as_mut().reload();
                }
            }
        }
        let get = |k: &str| ui[k].as_str().unwrap_or("auto").to_owned();
        let mut look = crate::theme::resolve(&get("style"), &get("palette"), &get("icons"), dark);
        look["plainPreview"] = (ui["preview_format"] == "plain").into();
        json_qs(&look)
    }

    fn config_get(self: Pin<&mut Self>) -> QString {
        let r = self.call::<ConfigResult>(method::CONFIG_GET, serde_json::json!({}));
        config_reply(r)
    }

    fn config_set(self: Pin<&mut Self>, params: &QString) -> QString {
        let params: ConfigSetParams = match serde_json::from_str(&params.to_string()) {
            Ok(p) => p,
            Err(e) => return json_qs(&serde_json::json!({ "error": format!("bad settings request: {e}") })),
        };
        let r = self.call::<ConfigResult>(method::CONFIG_SET, params);
        config_reply(r)
    }

    fn paste_status(&self) -> QString {
        match self.call::<PasteStatus>(method::PASTE_STATUS, serde_json::json!({})) {
            Ok(s) => json_qs(&s),
            Err(e) => json_qs(&serde_json::json!({ "error": e.to_string() })),
        }
    }

    fn paste(&self, id: i64, plain: bool) -> QString {
        let why = match self.call::<PasteResult>(method::PASTE, PasteParams { id, plain, file: None }) {
            Ok(r) => r.reason.unwrap_or_default(),
            Err(e) => e.to_string(),
        };
        QString::from(why.as_str())
    }

    fn encryption(&self, what: &QString, recovery_key: &QString) {
        let (qt, what, key) = (self.qt_thread(), what.to_string(), recovery_key.to_string());
        std::thread::spawn(move || {
            let params = if key.is_empty() { serde_json::json!({}) } else { serde_json::json!({ "recovery_key": key }) };
            let reply = Client::connect().and_then(|mut c| c.call::<serde_json::Value>(&format!("encryption.{what}"), params));
            let reply = match reply {
                Ok(v) => v,
                Err(ClientError::Rpc(e)) => serde_json::json!({ "error": e.message }),
                Err(e) => serde_json::json!({ "error": e.to_string() }),
            };
            let _ = qt.queue(move |m| m.encryption_reply(QString::from(what.as_str()), json_qs(&reply)));
        });
    }

    fn shortcut_get(&self, id: i64) -> QString {
        shortcut_reply(self.call(method::SHORTCUT_GET, ShortcutGetParams { id: (id >= 0).then_some(id) }))
    }

    fn shortcut_set(&self, id: i64, key: &QString, replace: bool) -> QString {
        shortcut_reply(self.call(method::SHORTCUT_SET, ShortcutSetParams { key: key.to_string(), replace, id: (id >= 0).then_some(id) }))
    }

    fn key_text(&self, key: i32, modifiers: i32) -> QString {
        QString::from(yankit_proto::keys::format(yankit_proto::keys::from_event(key, modifiers)).as_str())
    }

    fn scripts(&self) -> QString {
        match self.call::<ScriptsResult>(method::SCRIPTS, serde_json::json!({})) {
            Ok(r) => json_qs(&r),
            Err(e) => json_qs(&serde_json::json!({ "error": e.to_string() })),
        }
    }

    fn open_settings(self: Pin<&mut Self>) -> bool {
        // By name: after an update, current_exe is "yankit-ui (deleted)".
        let program = std::env::current_exe()
            .ok()
            .map(|p| p.with_file_name("yankit-ui"))
            .filter(|p| p.exists())
            .unwrap_or_else(|| "yankit-ui".into());
        let null = std::process::Stdio::null;
        match std::process::Command::new(&program).arg("--settings").stdin(null()).stdout(null()).stderr(null()).spawn() {
            Ok(mut child) => {
                // Reap it when its window closes.
                std::thread::spawn(move || child.wait());
                true
            }
            Err(e) => {
                self.set_op_error(QString::from(format!("cannot start {}: {e}", program.display()).as_str()));
                false
            }
        }
    }

    fn make_folder(&self, path: &QString) -> QString {
        match std::fs::create_dir_all(path.to_string()) {
            Ok(()) => QString::default(),
            Err(e) => QString::from(format!("{path}: {e}").as_str()),
        }
    }

    fn config_reload(self: Pin<&mut Self>) -> QString {
        let r = self.call::<ConfigResult>(method::CONFIG_RELOAD, serde_json::json!({}));
        config_reply(r)
    }

    fn on_connection(mut self: Pin<&mut Self>, up: bool) {
        if up {
            self.as_mut().reload(); // catch up on anything missed while disconnected
            self.as_mut().stats();
            self.history_touched();
        } else {
            self.as_mut().set_connected(false);
            self.as_mut().set_skipping(false);
            self.set_error_text(QString::from("Lost connection to yankitd; retrying…"));
        }
    }
}

unsafe extern "C" {
    /// In blur.cpp.
    safe fn yankit_set_blur(on: bool, x: i32, y: i32, w: i32, h: i32, radius: i32) -> bool;
}

fn untilde(path: &str) -> std::path::PathBuf {
    match (path.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => std::path::Path::new(&home).join(rest),
        _ => path.into(),
    }
}

/// The user's folder for downloads, in their language, or their home.
fn downloads() -> String {
    let config = std::env::var("XDG_CONFIG_HOME").map_or_else(|_| untilde("~/.config"), Into::into);
    let dirs = std::fs::read_to_string(config.join("user-dirs.dirs")).unwrap_or_default();
    let set = dirs.lines().find_map(|l| l.trim().strip_prefix("XDG_DOWNLOAD_DIR=")).map(|v| v.trim_matches('"').replace("$HOME/", "~/"));
    let dir = set.unwrap_or_else(|| "~/Downloads".into());
    if untilde(&dir).is_dir() { dir.trim_end_matches('/').to_owned() } else { "~".into() }
}

/// A snippet as Qt "styled text" with the matches marked. The text itself is
/// escaped, or copied HTML would be rendered, and its images loaded.
fn markup(s: &Snippet) -> String {
    let mut out = String::new();
    for (i, c) in s.text.chars().enumerate() {
        let i = i as u32;
        if s.ranges.iter().any(|r| r.0 == i) {
            out.push_str("<b><u>");
        }
        match c {
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            c => out.push(c),
        }
        if s.ranges.iter().any(|r| r.0 + r.1 == i + 1) {
            out.push_str("</u></b>");
        }
    }
    out
}

fn shortcut_reply(r: Result<ShortcutResult, ClientError>) -> QString {
    json_qs(&match r {
        Ok(r) => serde_json::to_value(r).unwrap_or_default(),
        Err(ClientError::Rpc(e)) => serde_json::json!({ "error": e.message, "taken": e.code == yankit_proto::RpcError::SHORTCUT_TAKEN }),
        Err(e) => serde_json::json!({ "error": e.to_string() }),
    })
}

/// A `config.*` reply for QML: the `ConfigResult`, or `{"error": message}`.
fn config_reply(r: Result<ConfigResult, ClientError>) -> QString {
    match r {
        Ok(res) => json_qs(&res),
        Err(ClientError::Connect(..)) => json_qs(&serde_json::json!({ "error": "yankitd is not running" })),
        Err(e) => json_qs(&serde_json::json!({ "error": e.to_string() })),
    }
}

/// `text` as a QR code SVG in a `data:` URL, with a white quiet zone so it
/// scans on any background. Uses the strongest error correction that fits.
fn qr_data_url(text: &str) -> Option<String> {
    use qrcode::{EcLevel, QrCode, render::svg};
    let code = [EcLevel::M, EcLevel::L].into_iter().find_map(|ec| QrCode::with_error_correction_level(text, ec).ok())?;
    let svg = code
        .render::<svg::Color>()
        .dark_color(svg::Color("#000000"))
        .light_color(svg::Color("#ffffff"))
        .quiet_zone(true)
        .module_dimensions(1, 1)
        .build();
    let mut url = String::with_capacity(svg.len() + 64);
    url.push_str("data:image/svg+xml;charset=utf-8,");
    for c in svg.chars() {
        match c {
            '#' => url.push_str("%23"),
            '%' => url.push_str("%25"),
            '<' => url.push_str("%3C"),
            '>' => url.push_str("%3E"),
            '"' => url.push_str("%22"),
            ' ' => url.push_str("%20"),
            c => url.push(c),
        }
    }
    Some(url)
}

/// Keep a `subscribe` connection open (reconnecting with backoff) and queue
/// every event onto the Qt thread.
fn spawn_subscriber(qt: cxx_qt::CxxQtThread<qobject::ClipModel>, ui: bool) {
    std::thread::Builder::new()
        .name("yankit-subscribe".into())
        .spawn(move || {
            let mut was_up = true;
            loop {
                let session = (|| -> Result<(), ClientError> {
                    let mut c = Client::connect()?;
                    let _: serde_json::Value = c.call(method::SUBSCRIBE, SubscribeParams { ui })?;
                    if !was_up {
                        let _ = qt.queue(|m| m.on_connection(true));
                    }
                    was_up = true;
                    loop {
                        let n = c.next_notification()?;
                        if qt.queue(move |m| m.on_notification(n)).is_err() {
                            return Ok(()); // the model is gone: app is quitting
                        }
                    }
                })();
                if session.is_ok() {
                    return;
                }
                if was_up {
                    was_up = false;
                    if qt.queue(|m| m.on_connection(false)).is_err() {
                        return;
                    }
                }
                std::thread::sleep(std::time::Duration::from_secs(1));
            }
        })
        .expect("spawn subscriber thread");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn markup_escapes_the_text() {
        let s = Snippet { text: "<img src=\"x\"> & é".into(), ranges: vec![(0, 4), (16, 1)] };
        assert_eq!(markup(&s), "<b><u>&lt;img</u></b> src=&quot;x&quot;&gt; &amp; <b><u>é</u></b>");
    }
}

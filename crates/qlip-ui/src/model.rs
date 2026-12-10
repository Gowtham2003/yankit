//! `ClipModel`: the history list exposed to QML.
//!
//! Rows are loaded in pages (`canFetchMore`/`fetchMore`), never all at once.
//! A background thread holds a `subscribe` connection to qlipd and queues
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
        #[qproperty(QString, kind_filter)]
        #[qproperty(i32, total)]
        #[qproperty(bool, connected)]
        #[qproperty(QString, error_text)]
        #[qproperty(QString, theme_json)]
        #[qproperty(bool, start_visible)]
        /// Message of the last failed edit / action (empty after a success).
        #[qproperty(QString, op_error)]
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
        /// Connect to qlipd and start receiving live updates.
        #[qinvokable]
        fn start(self: Pin<&mut ClipModel>);
        /// Reload from the first page with the current query and filter.
        #[qinvokable]
        fn reload(self: Pin<&mut ClipModel>);
        /// Copy the entry at `row` (to the primary selection instead if `primary`).
        #[qinvokable]
        fn activate(self: Pin<&mut ClipModel>, row: i32, primary: bool) -> bool;
        #[qinvokable]
        fn toggle_pin(self: Pin<&mut ClipModel>, row: i32);
        #[qinvokable]
        fn remove(self: Pin<&mut ClipModel>, row: i32);
        /// Full text of the entry at `row` (empty if it has none).
        #[qinvokable]
        fn full_text(self: &ClipModel, row: i32) -> QString;
        /// Image URL (file:// or data:) for image entries, else empty.
        #[qinvokable]
        fn image_source(self: &ClipModel, row: i32) -> QString;
        /// Stored MIME types, comma-separated.
        #[qinvokable]
        fn mime_list(self: &ClipModel, row: i32) -> QString;
        /// Replace the text of the entry at `row`. Returns the edited entry's
        /// new row (-1 if the current view hides it), or -2 on failure with
        /// the message in `op_error`.
        #[qinvokable]
        fn edit(self: Pin<&mut ClipModel>, row: i32, text: &QString) -> i32;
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

        /// A UI request from `qlip toggle` / `qlip show`.
        #[qsignal]
        fn toggle_requested(self: Pin<&mut ClipModel>);
        #[qsignal]
        fn show_requested(self: Pin<&mut ClipModel>);
    }

    impl cxx_qt::Threading for ClipModel {}
}

use std::cell::RefCell;
use std::collections::HashMap;
use std::pin::Pin;

use cxx_qt::{CxxQtType, Threading};
use cxx_qt_lib::{QByteArray, QHash, QHashPair_i32_QByteArray, QModelIndex, QString, QVariant, QVector};
use qlip_proto::{
    ActionsResult, ActivateParams, Client, ClientError, EditParams, Entry, EntrySummary, IdParams, IdsParams, Kind,
    ListParams, ListResult, Notification, ReadParams, ReadResult, RunActionParams, RunActionResult, SubscribeParams,
    Target, method,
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
}

pub struct ClipModelRust {
    query: QString,
    kind_filter: QString,
    total: i32,
    connected: bool,
    error_text: QString,
    theme_json: QString,
    start_visible: bool,
    op_error: QString,

    items: Vec<EntrySummary>,
    /// Request connection used from the Qt thread (reconnected on demand).
    client: RefCell<Option<Client>>,
    /// Image sources by entry id (data: URLs are costly to rebuild).
    images: RefCell<HashMap<i64, String>>,
    started: bool,
}

impl Default for ClipModelRust {
    fn default() -> Self {
        Self {
            query: QString::default(),
            kind_filter: QString::default(),
            total: 0,
            connected: false,
            error_text: QString::default(),
            theme_json: QString::from(crate::theme::load().as_str()),
            start_visible: std::env::args().any(|a| a == "--show"),
            op_error: QString::default(),
            items: Vec::new(),
            client: RefCell::new(None),
            images: RefCell::new(HashMap::new()),
            started: false,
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
                    tracing_warn(&format!("qlipd connection lost ({e}); reconnecting"));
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
            kinds: Kind::parse(&filter).into_iter().collect(),
            pinned: (filter == "pinned").then_some(true),
            origin: None,
        }
    }

    /// Whether a new or bumped entry belongs at the top of the current view.
    fn matches_view(&self, e: &EntrySummary) -> bool {
        if !self.query.to_string().trim().is_empty() {
            return false; // search results are only refreshed by reload()
        }
        match self.kind_filter.to_string().as_str() {
            "" => true,
            "pinned" => e.pinned,
            k => Kind::parse(k) == Some(e.kind),
        }
    }

    fn row_of(&self, id: i64) -> Option<usize> {
        self.items.iter().position(|e| e.id == id)
    }
}

fn tracing_warn(msg: &str) {
    eprintln!("qlip-ui: {msg}");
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
            role::KIND => qs(e.kind.as_str()),
            role::PREVIEW => qs(&e.preview),
            role::AGE => qs(&age(e.last_used_at)),
            role::PINNED => QVariant::from(&e.pinned),
            role::SOURCE_URL => qs(e.source_url.as_deref().unwrap_or("")),
            role::SIZE => qs(&human(e.size_bytes)),
            role::USES => QVariant::from(&e.use_count),
            role::THUMB if e.kind == Kind::Image => qs(&self.image_for(e.id)),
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
        ] {
            roles.insert(id, QByteArray::from(name));
        }
        roles
    }

    fn row_count(&self, parent: &QModelIndex) -> i32 {
        if parent.is_valid() { 0 } else { self.items.len() as i32 }
    }

    fn can_fetch_more(&self, parent: &QModelIndex) -> bool {
        !parent.is_valid() && (self.items.len() as i32) < self.total
    }

    fn fetch_more(mut self: Pin<&mut Self>, _parent: &QModelIndex) {
        let params = self.list_params(self.items.len() as u32);
        match self.call::<ListResult>(method::LIST, params) {
            Ok(page) if !page.items.is_empty() => {
                let first = self.items.len() as i32;
                let last = first + page.items.len() as i32 - 1;
                unsafe { self.as_mut().begin_insert_rows(&QModelIndex::default(), first, last) };
                self.as_mut().rust_mut().get_mut().items.extend(page.items);
                unsafe { self.as_mut().end_insert_rows() };
                self.as_mut().set_total(page.total as i32);
            }
            Ok(page) => self.as_mut().set_total(page.total as i32),
            Err(e) => self.set_failure(&e),
        }
    }

    fn start(mut self: Pin<&mut Self>) {
        if self.started {
            return;
        }
        self.as_mut().rust_mut().get_mut().started = true;
        spawn_subscriber(self.qt_thread());
        self.reload();
    }

    fn reload(mut self: Pin<&mut Self>) {
        let params = self.list_params(0);
        let result = self.call::<ListResult>(method::LIST, params);
        unsafe { self.as_mut().begin_reset_model() };
        match result {
            Ok(page) => {
                let total = page.total as i32;
                self.as_mut().rust_mut().get_mut().items = page.items;
                unsafe { self.as_mut().end_reset_model() };
                self.as_mut().set_total(total);
                self.as_mut().set_connected(true);
                self.as_mut().set_error_text(QString::default());
            }
            Err(e) => {
                self.as_mut().rust_mut().get_mut().items.clear();
                unsafe { self.as_mut().end_reset_model() };
                self.as_mut().set_total(0);
                self.set_failure(&e);
            }
        }
    }

    fn set_failure(mut self: Pin<&mut Self>, e: &ClientError) {
        let connected = !matches!(e, ClientError::Connect(..) | ClientError::Io(_));
        self.as_mut().set_connected(connected);
        let text = match e {
            ClientError::Connect(..) => "qlipd is not running. Start it with: qlipd &".to_owned(),
            e => e.to_string(),
        };
        self.set_error_text(QString::from(text.as_str()));
    }

    fn activate(self: Pin<&mut Self>, row: i32, primary: bool) -> bool {
        let Some(id) = self.id_at(row) else { return false };
        let target = if primary { Target::Primary } else { Target::Clipboard };
        match self.call::<EntrySummary>(method::ACTIVATE, ActivateParams { id, target }) {
            Ok(_) => true,
            Err(e) => {
                self.set_failure(&e);
                false
            }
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
        // The daemon's entries_removed event removes the row.
        if let Err(e) = self.call::<serde_json::Value>(method::DELETE, IdsParams { ids: vec![id] }) {
            self.as_mut().set_failure(&e);
        }
    }

    fn full_text(&self, row: i32) -> QString {
        let Some(id) = self.id_at(row) else { return QString::default() };
        match self.call::<Entry>(method::GET, IdParams { id }) {
            Ok(e) => QString::from(e.text.unwrap_or_default().as_str()),
            Err(_) => QString::default(),
        }
    }

    fn image_source(&self, row: i32) -> QString {
        match usize::try_from(row).ok().and_then(|r| self.items.get(r)) {
            Some(e) if e.kind == Kind::Image => QString::from(self.image_for(e.id).as_str()),
            _ => QString::default(),
        }
    }

    fn mime_list(&self, row: i32) -> QString {
        let Some(id) = self.id_at(row) else { return QString::default() };
        match self.call::<Entry>(method::GET, IdParams { id }) {
            Ok(e) => QString::from(e.mimes.join(", ").as_str()),
            Err(_) => QString::default(),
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
                self.upsert(entry, n.method == "entry_added");
            }
            "entries_removed" => {
                let ids: Vec<i64> = serde_json::from_value(n.params["ids"].clone()).unwrap_or_default();
                for id in ids {
                    if let Some(row) = self.row_of(id) {
                        self.as_mut().remove_row(row);
                        let total = self.total - 1;
                        self.as_mut().set_total(total.max(0));
                    }
                    self.images.borrow_mut().remove(&id);
                }
            }
            "history_changed" => {
                self.images.borrow_mut().clear();
                self.reload();
            }
            "ui_toggle" => self.toggle_requested(),
            "ui_show" => self.show_requested(),
            _ => {}
        }
    }

    /// Apply a new or changed entry: rows that became most recent move to the top.
    fn upsert(mut self: Pin<&mut Self>, entry: EntrySummary, is_new: bool) {
        let belongs = self.matches_view(&entry);
        match self.row_of(entry.id) {
            Some(row) => {
                let moved_up = entry.last_used_at > self.items[row].last_used_at;
                if moved_up && belongs && row > 0 {
                    self.as_mut().remove_row(row);
                    self.as_mut().insert_top(entry);
                } else if !belongs && self.kind_filter.to_string() == "pinned" && !entry.pinned {
                    self.as_mut().remove_row(row);
                } else {
                    self.as_mut().rust_mut().get_mut().items[row] = entry;
                    let idx = self.index(row as i32, 0, &QModelIndex::default());
                    self.as_mut().data_changed(&idx, &idx, &QVector::<i32>::default());
                }
            }
            None if belongs => {
                // An updated entry that was not loaded yet also moved to the top
                // in the store, so page offsets stay consistent either way.
                self.as_mut().insert_top(entry);
                if is_new {
                    let total = self.total + 1;
                    self.as_mut().set_total(total);
                }
            }
            None => {}
        }
    }

    fn insert_top(mut self: Pin<&mut Self>, entry: EntrySummary) {
        unsafe { self.as_mut().begin_insert_rows(&QModelIndex::default(), 0, 0) };
        self.as_mut().rust_mut().get_mut().items.insert(0, entry);
        unsafe { self.as_mut().end_insert_rows() };
    }

    fn remove_row(mut self: Pin<&mut Self>, row: usize) {
        unsafe { self.as_mut().begin_remove_rows(&QModelIndex::default(), row as i32, row as i32) };
        self.as_mut().rust_mut().get_mut().items.remove(row);
        unsafe { self.as_mut().end_remove_rows() };
    }

    fn on_connection(mut self: Pin<&mut Self>, up: bool) {
        if up {
            self.reload(); // catch up on anything missed while disconnected
        } else {
            self.as_mut().set_connected(false);
            self.set_error_text(QString::from("Lost connection to qlipd; retrying…"));
        }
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
fn spawn_subscriber(qt: cxx_qt::CxxQtThread<qobject::ClipModel>) {
    std::thread::Builder::new()
        .name("qlip-subscribe".into())
        .spawn(move || {
            let mut was_up = true;
            loop {
                let session = (|| -> Result<(), ClientError> {
                    let mut c = Client::connect()?;
                    let _: serde_json::Value = c.call(method::SUBSCRIBE, SubscribeParams { ui: true })?;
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

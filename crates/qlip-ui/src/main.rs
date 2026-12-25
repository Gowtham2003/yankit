//! qlip-ui: the clipboard history popup (DESIGN.md §9).
//!
//!     qlip-ui          start hidden; `qlip toggle` shows it
//!     qlip-ui --show   start and show immediately
//!     qlip-ui --manager  open the manager window instead (DESIGN.md §9.3)
//!     qlip-ui --settings open the manager window on its Settings page

mod model;
mod rich;
mod theme;

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QString, QUrl};

unsafe extern "C" {
    /// In blur.cpp.
    safe fn qlip_allow_translucent_windows();
    /// In offline.cpp. The engine must be valid.
    fn qlip_prepare_engine(engine: *mut QQmlApplicationEngine);
    fn qlip_is_loaded(engine: *const QQmlApplicationEngine) -> bool;
}

fn main() {
    let mut app = QGuiApplication::new();
    if let Some(mut app) = app.as_mut() {
        app.as_mut().set_application_name(&QString::from("qlip"));
        // Qt appends " — <display name>" to window titles unless they are
        // equal, so the manager's display name is its whole title.
        let manager = std::env::args().any(|a| a == "--manager" || a == "--settings");
        let name = if manager { "qlip — Clipboard history" } else { "qlip" };
        app.as_mut().set_application_display_name(&QString::from(name));
    }
    QGuiApplication::set_desktop_file_name(&QString::from("io.github.gowtham2003.qlip"));
    qlip_allow_translucent_windows();
    let mut engine = QQmlApplicationEngine::new();
    if let Some(mut engine) = engine.as_mut() {
        // Before anything is loaded.
        unsafe { qlip_prepare_engine(std::pin::Pin::get_unchecked_mut(engine.as_mut())) };
        engine.as_mut().load(&QUrl::from("qrc:/qt/qml/dev/qlip/qml/Main.qml"));
        // For example, a Qt module is missing. Do not stay around unseen.
        if !unsafe { qlip_is_loaded(&*engine) } {
            eprintln!("qlip-ui: the user interface cannot be loaded (see above)");
            std::process::exit(1);
        }
    }
    if let Some(app) = app.as_mut() {
        std::process::exit(app.exec());
    }
}

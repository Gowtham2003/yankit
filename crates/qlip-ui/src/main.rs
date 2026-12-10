//! qlip-ui: the clipboard history popup (DESIGN.md §9).
//!
//!     qlip-ui          start hidden; `qlip toggle` shows it
//!     qlip-ui --show   start and show immediately
//!     qlip-ui --manager  open the manager window instead (DESIGN.md §9.3)

mod model;
mod theme;

use cxx_qt_lib::{QGuiApplication, QQmlApplicationEngine, QString, QUrl};

fn main() {
    let mut app = QGuiApplication::new();
    if let Some(mut app) = app.as_mut() {
        app.as_mut().set_application_name(&QString::from("qlip"));
        // Qt appends " — <display name>" to window titles unless they are
        // equal, so the manager's display name is its whole title.
        let name = if std::env::args().any(|a| a == "--manager") { "qlip — Clipboard history" } else { "qlip" };
        app.as_mut().set_application_display_name(&QString::from(name));
    }
    QGuiApplication::set_desktop_file_name(&QString::from("dev.qlip.qlip"));
    let mut engine = QQmlApplicationEngine::new();
    if let Some(engine) = engine.as_mut() {
        engine.load(&QUrl::from("qrc:/qt/qml/dev/qlip/qml/Main.qml"));
    }
    if let Some(app) = app.as_mut() {
        std::process::exit(app.exec());
    }
}

//! The tray icon (StatusNotifierItem), by default shown only while recording
//! is paused. It never carries clipboard content: any program on the session
//! bus can read the menu.

use std::sync::Arc;

use ksni::menu::StandardItem;
use ksni::{Handle, MenuItem, ToolTip, TrayMethods};
use yankit_proto::DaemonEvent;
use tokio::sync::broadcast::error::RecvError;

use crate::actions::spawn_detached;
use crate::config::Tray as Mode;
use crate::daemon::{Daemon, now_ms};
use crate::pause::Pause;

const SHORT_PAUSE_MS: i64 = 10 * 60 * 1000;

struct Icon {
    daemon: Arc<Daemon>,
    paused: Option<Pause>,
    /// The next copy is not saved.
    skipping: bool,
}

impl Icon {
    fn toggle_pause(&mut self) {
        self.daemon.set_paused(if self.daemon.paused().is_some() { None } else { Some(Pause::default()) });
    }
}

impl ksni::Tray for Icon {
    fn id(&self) -> String {
        "yankit".into()
    }
    fn title(&self) -> String {
        "yankit".into()
    }
    fn icon_name(&self) -> String {
        // Not an overlay on the clipboard icon: that is unreadable at 22 px.
        match self.paused {
            Some(_) => "media-playback-pause",
            None if self.skipping => "view-hidden",
            None => "edit-paste",
        }
        .into()
    }
    fn tool_tip(&self) -> ToolTip {
        let description = match self.paused {
            None if self.skipping => "The next copy is not saved",
            None => "Recording the clipboard",
            Some(Pause { until: None }) => "Recording is paused. Middle-click to resume.",
            Some(Pause { until: Some(_) }) => "Recording is paused and will resume by itself. Middle-click to resume now.",
        };
        ToolTip { title: "yankit".into(), description: description.into(), ..Default::default() }
    }
    fn activate(&mut self, _x: i32, _y: i32) {
        if self.daemon.show_ui() == 0 {
            launch_ui("--show");
        }
    }
    fn secondary_activate(&mut self, _x: i32, _y: i32) {
        self.toggle_pause();
    }
    fn menu(&self) -> Vec<MenuItem<Self>> {
        fn item(label: &str, run: impl Fn(&mut Icon) + Send + 'static) -> MenuItem<Icon> {
            StandardItem { label: label.into(), activate: Box::new(run), ..Default::default() }.into()
        }
        let mut items = vec![
            item("Open history", |t| ksni::Tray::activate(t, 0, 0)),
            item("Manager", |_| launch_ui("--manager")),
            MenuItem::Separator,
        ];
        if self.paused.is_some() {
            items.push(item("Resume recording", |t| t.daemon.set_paused(None)));
        } else {
            items.push(item("Pause recording", |t| t.daemon.set_paused(Some(Pause::default()))));
            items.push(item("Pause for 10 minutes", |t| {
                t.daemon.set_paused(Some(Pause { until: Some(now_ms() + SHORT_PAUSE_MS) }));
            }));
        }
        if self.paused.is_none() {
            items.push(if self.skipping {
                item("Save the next copy after all", |t| t.daemon.cancel_skip())
            } else {
                item("Don't save the next copy", |t| t.daemon.skip_next(None))
            });
        }
        items.push(MenuItem::Separator);
        items.push(item("Settings", |_| launch_ui("--settings")));
        items
    }
}

/// Show, update and hide the icon as recording and the settings change.
pub async fn run(daemon: Arc<Daemon>) {
    let mut events = daemon.subscribe();
    let mut shown: Option<Handle<Icon>> = None;
    loop {
        let (paused, skipping) = (daemon.paused(), daemon.skipping());
        let wanted = match daemon.settings().cfg.ui.tray {
            Mode::Always => true,
            Mode::Paused => paused.is_some() || skipping,
            Mode::Never => false,
        };
        if shown.as_ref().is_some_and(|h| h.is_closed()) {
            shown = None;
        }
        match (&shown, wanted) {
            (None, true) => {
                let icon = Icon { daemon: Arc::clone(&daemon), paused, skipping };
                // At login yankitd can be up before the panel: wait for it.
                match icon.assume_sni_available(true).spawn().await {
                    Ok(h) => shown = Some(h),
                    Err(e) => tracing::warn!("no tray icon: {e}"),
                }
            }
            (Some(h), true) => {
                h.update(|t| (t.paused, t.skipping) = (paused, skipping)).await;
            }
            (Some(h), false) => {
                h.shutdown().await;
                shown = None;
            }
            (None, false) => {}
        }
        loop {
            match events.recv().await {
                Ok(DaemonEvent::PausedChanged { .. } | DaemonEvent::SkipNextChanged { .. } | DaemonEvent::ConfigChanged) | Err(RecvError::Lagged(_)) => break,
                Ok(_) => {}
                Err(RecvError::Closed) => return,
            }
        }
    }
}

/// Start yankit-ui: the binary next to this one, else from PATH.
fn launch_ui(mode: &str) {
    let sibling = std::env::current_exe().ok().map(|p| p.with_file_name("yankit-ui")).filter(|p| p.exists());
    let program = sibling.unwrap_or_else(|| "yankit-ui".into());
    if let Err(e) = spawn_detached(tokio::process::Command::new(&program).arg(mode)) {
        tracing::error!("cannot start {}: {e}", program.display());
    }
}

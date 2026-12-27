//! The Wayland side runs on its own OS thread, blocked in `wait_timeout`.
//! Captures flow out through a tokio channel; commands flow in through a std
//! channel plus a `Waker` that interrupts the blocking wait.

use std::sync::mpsc;

use yankit_wayland::{Clipboard, Event, ReadOptions, Representation, Selection, Waker};
use tokio::sync::mpsc as tmpsc;

pub enum Command {
    Set(Selection, Vec<Representation>),
    /// Prevent-empty refill: set only if the selection is still empty.
    Refill(Selection, Vec<Representation>),
    /// Replace the clipboard with nothing, unless something was just copied.
    Clear,
    /// New settings: what to read from now on.
    Options(ReadOptions),
}

#[derive(Clone)]
pub struct WaylandHandle {
    tx: mpsc::Sender<Command>,
    waker: Waker,
    pub protocol: String,
    pub supports_primary: bool,
}

impl WaylandHandle {
    pub fn send(&self, cmd: Command) -> bool {
        let ok = self.tx.send(cmd).is_ok();
        self.waker.wake();
        ok
    }
}

/// What the Wayland thread reports to the daemon.
pub enum WlMessage {
    Event(Event),
    /// The thread stopped (compositor gone, device finished); the daemon should exit.
    Fatal(String),
}

pub fn spawn(mut opts: ReadOptions) -> Result<(WaylandHandle, tmpsc::UnboundedReceiver<WlMessage>), yankit_wayland::Error> {
    let mut cb = Clipboard::connect()?;
    let protocol = match cb.protocol() {
        yankit_wayland::Protocol::Ext => "ext-data-control-v1".to_owned(),
        yankit_wayland::Protocol::Wlr(v) => format!("wlr-data-control-v1 (v{v})"),
    };
    let supports_primary = cb.supports_primary();
    let (cmd_tx, cmd_rx) = mpsc::channel::<Command>();
    let (ev_tx, ev_rx) = tmpsc::unbounded_channel();
    let waker = cb.waker();

    std::thread::Builder::new()
        .name("yankit-wayland".into())
        .spawn(move || {
            loop {
                match cb.wait_timeout(&opts, None) {
                    Ok(events) => {
                        for e in events {
                            if ev_tx.send(WlMessage::Event(e)).is_err() {
                                return; // daemon is shutting down
                            }
                        }
                    }
                    Err(e) => {
                        let _ = ev_tx.send(WlMessage::Fatal(e.to_string()));
                        return;
                    }
                }
                while let Ok(cmd) = cmd_rx.try_recv() {
                    match cmd {
                        Command::Set(sel, reps) => {
                            if let Err(e) = cb.set(sel, reps) {
                                tracing::warn!(?sel, "cannot set selection: {e}");
                            }
                        }
                        Command::Refill(sel, reps) => match cb.set_if_empty(sel, reps) {
                            Ok(true) => {}
                            Ok(false) => tracing::debug!(?sel, "refill skipped: something new was copied"),
                            Err(e) => tracing::warn!(?sel, "cannot refill selection: {e}"),
                        },
                        Command::Clear => match cb.clear() {
                            Ok(true) => tracing::info!("emptied the clipboard"),
                            Ok(false) => tracing::debug!("not emptied: something new was copied"),
                            Err(e) => tracing::warn!("cannot empty the clipboard: {e}"),
                        },
                        Command::Options(o) => opts = o,
                    }
                }
            }
        })
        .expect("spawn wayland thread");

    Ok((
        WaylandHandle { tx: cmd_tx, waker, protocol, supports_primary },
        ev_rx,
    ))
}

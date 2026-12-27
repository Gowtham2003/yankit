//! Wayland clipboard access for yankit.
//!
//! Watches the clipboard and primary selection in the background and can take
//! ownership of them, using `ext-data-control-v1` when the compositor offers it
//! and falling back to `wlr-data-control-unstable-v1` (Plasma 5.27, wlroots).
//!
//! The API is deliberately synchronous: [`Clipboard::wait`] blocks until the
//! compositor sends something, then returns high-level [`Event`]s with the
//! data already read. The daemon runs this on a dedicated thread.

mod glue;
mod keyboard;
mod mime;

use std::collections::HashMap;
use std::io::Read;
use std::os::fd::{AsFd, OwnedFd};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};

use wayland_client::backend::ObjectId;
use wayland_client::globals::registry_queue_init;
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::{Connection, EventQueue, Proxy, QueueHandle};

pub use keyboard::{Keyboard, wait_released};

use glue::{Device, Manager, Offer, Source};
pub use mime::{SECRET_HINT_MIME, choose_mimes, is_text_mime};

/// Prefix of the marker MIME type yankit adds to every selection it owns.
/// The full type carries the owning process id, see [`Clipboard::own_mime`].
pub const OWN_MIME_PREFIX: &str = "application/x-yankit-source";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Selection {
    Clipboard,
    Primary,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Protocol {
    /// `ext-data-control-v1` (staging, Plasma 6.x and newer compositors).
    Ext,
    /// `zwlr-data-control-unstable-v1` with the bound version.
    Wlr(u32),
}

#[derive(Debug, Clone)]
pub struct Representation {
    pub mime: String,
    pub data: Vec<u8>,
}

#[derive(Debug, Clone)]
pub struct Capture {
    pub selection: Selection,
    /// Every MIME type the source offered, in the order it offered them.
    pub offered: Vec<String>,
    /// The representations yankit chose to read, successfully read.
    pub reps: Vec<Representation>,
    /// Representations that were wanted but skipped (too large, timed out, I/O error).
    pub skipped: Vec<(String, String)>,
    /// Time spent reading the data.
    pub read_time: Duration,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IgnoreReason {
    /// The selection is one yankit itself (this process) owns.
    OwnSource,
    /// The source marked the data as a secret (`x-kde-passwordManagerHint: secret`).
    Secret,
    /// None of the offered MIME types are ones yankit stores.
    NothingWanted,
    /// Every wanted representation failed to read.
    ReadFailed,
}

#[derive(Debug, Clone)]
pub enum Event {
    Captured(Capture),
    /// The selection became empty (typically the owning app exited).
    Cleared(Selection),
    /// Another program asked for the content yankit put on the clipboard, `after`
    /// this long. It can be a paste, or a tool that looks at every copy.
    Read { after: Duration },
    Ignored {
        selection: Selection,
        reason: IgnoreReason,
        offered: Vec<String>,
    },
}

#[derive(Debug, Clone)]
pub struct ReadOptions {
    /// Representations larger than this are skipped.
    pub max_bytes: usize,
    /// Upper bound for reading all representations of one offer.
    pub timeout: Duration,
    /// Whether primary-selection changes are reported.
    pub primary: bool,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            max_bytes: 50 * 1024 * 1024,
            timeout: Duration::from_secs(2),
            primary: true,
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("cannot connect to the Wayland display: {0}")]
    Connect(#[from] wayland_client::ConnectError),
    #[error("cannot read Wayland globals: {0}")]
    Globals(#[from] wayland_client::globals::GlobalError),
    #[error("cannot bind Wayland global: {0}")]
    Bind(#[from] wayland_client::globals::BindError),
    #[error("Wayland dispatch failed: {0}")]
    Dispatch(#[from] wayland_client::DispatchError),
    #[error("Wayland connection error: {0}")]
    Backend(#[from] wayland_client::backend::WaylandError),
    #[error(
        "the compositor supports neither ext-data-control-v1 nor wlr-data-control-unstable-v1 \
         (GNOME/Mutter is not supported)"
    )]
    NoDataControl,
    #[error("this desktop does not let programs send keys (it needs KDE Plasma 6.8 or later)")]
    NoKeyboard,
    #[error("the compositor advertised no wl_seat")]
    NoSeat,
    #[error("this compositor's data-control version cannot set the primary selection")]
    PrimaryUnsupported,
    #[error("the data-control device was destroyed by the compositor")]
    DeviceFinished,
    #[error("I/O error: {0}")]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

struct OfferInfo {
    obj: Offer,
    mimes: Vec<String>,
}

/// Wayland-side state, mutated by the `Dispatch` impls in [`glue`].
pub(crate) struct State {
    offers: HashMap<ObjectId, OfferInfo>,
    /// Selection changes received during the last dispatch, in order.
    pending: Vec<(Selection, Option<ObjectId>)>,
    /// Data served by our live sources.
    sources: HashMap<ObjectId, (Source, Arc<Vec<Representation>>)>,
    /// Our latest clipboard source, and when it was set.
    clipboard_source: Option<(ObjectId, Instant)>,
    /// `Event::Read`s not yet reported.
    reads: Vec<Event>,
    own_mime: String,
    finished: bool,
    /// Whether each selection had content after the last processed change.
    occupied: HashMap<Selection, bool>,
}

/// Wakes a thread blocked in [`Clipboard::wait_timeout`]. Cheap to clone.
#[derive(Clone)]
pub struct Waker(Arc<OwnedFd>);

impl Waker {
    pub fn wake(&self) {
        // EAGAIN means the pipe is full: a wake-up is already pending.
        let _ = rustix::io::write(&*self.0, &[1]);
    }
}

pub struct Clipboard {
    wake_rx: OwnedFd,
    wake_tx: Arc<OwnedFd>,
    conn: Connection,
    queue: EventQueue<State>,
    qh: QueueHandle<State>,
    state: State,
    manager: Manager,
    device: Device,
    _seat: WlSeat,
}

impl Clipboard {
    /// Connect to `$WAYLAND_DISPLAY` and start watching the first seat.
    pub fn connect() -> Result<Self> {
        let conn = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
        let qh = queue.handle();

        let seat: WlSeat = globals.bind(&qh, 1..=8, ()).map_err(|e| match e {
            wayland_client::globals::BindError::NotPresent => Error::NoSeat,
            e => e.into(),
        })?;

        let manager = if let Ok(m) = globals.bind(&qh, 1..=1, ()) {
            Manager::Ext(m)
        } else if let Ok(m) = globals.bind(&qh, 1..=2, ()) {
            Manager::Wlr(m)
        } else {
            return Err(Error::NoDataControl);
        };
        let device = manager.get_data_device(&seat, &qh);

        let mut state = State {
            offers: HashMap::new(),
            pending: Vec::new(),
            sources: HashMap::new(),
            clipboard_source: None,
            reads: Vec::new(),
            own_mime: format!("{OWN_MIME_PREFIX};pid={}", std::process::id()),
            finished: false,
            occupied: HashMap::new(),
        };
        // Receive the initial selection state so the first `wait` starts clean.
        queue.roundtrip(&mut state)?;

        let (wake_rx, wake_tx) = rustix::pipe::pipe_with(
            rustix::pipe::PipeFlags::CLOEXEC | rustix::pipe::PipeFlags::NONBLOCK,
        )
        .map_err(std::io::Error::from)?;

        Ok(Self {
            wake_rx,
            wake_tx: Arc::new(wake_tx),
            conn,
            queue,
            qh,
            state,
            manager,
            device,
            _seat: seat,
        })
    }

    pub fn protocol(&self) -> Protocol {
        match &self.manager {
            Manager::Ext(_) => Protocol::Ext,
            Manager::Wlr(m) => Protocol::Wlr(m.version()),
        }
    }

    /// Whether the compositor reports and lets us set the primary selection.
    pub fn supports_primary(&self) -> bool {
        match self.protocol() {
            Protocol::Ext => true,
            Protocol::Wlr(v) => v >= 2,
        }
    }

    /// The marker MIME type that identifies selections owned by this process.
    pub fn own_mime(&self) -> &str {
        &self.state.own_mime
    }

    /// Block until the compositor reports selection changes, then read them.
    ///
    /// May return an empty list (the dispatch carried no selection changes).
    pub fn wait(&mut self, opts: &ReadOptions) -> Result<Vec<Event>> {
        self.wait_timeout(opts, None)
    }

    /// Like [`wait`](Self::wait), but also returns (possibly with no events)
    /// once `timeout` elapses or a [`Waker`] from [`waker`](Self::waker) fires.
    pub fn wait_timeout(&mut self, opts: &ReadOptions, timeout: Option<Duration>) -> Result<Vec<Event>> {
        let deadline = timeout.map(|t| Instant::now() + t);
        loop {
            self.queue.dispatch_pending(&mut self.state)?;
            if self.state.finished {
                return Err(Error::DeviceFinished);
            }
            if !self.state.pending.is_empty() || !self.state.reads.is_empty() {
                return self.process_pending(opts);
            }
            match self.conn.flush() {
                Ok(()) => {}
                Err(wayland_client::backend::WaylandError::Io(e))
                    if e.kind() == std::io::ErrorKind::WouldBlock => {}
                Err(e) => return Err(e.into()),
            }
            let Some(guard) = self.queue.prepare_read() else {
                continue; // events already queued; dispatch them
            };

            let remaining = deadline.map(|d| d.saturating_duration_since(Instant::now()));
            let ts = remaining.map(|r| rustix::event::Timespec {
                tv_sec: r.as_secs() as _,
                tv_nsec: r.subsec_nanos() as _,
            });
            let (wl_ready, woken) = {
                let wl_fd = guard.connection_fd();
                let mut fds = [
                    rustix::event::PollFd::new(&wl_fd, rustix::event::PollFlags::IN),
                    rustix::event::PollFd::new(&self.wake_rx, rustix::event::PollFlags::IN),
                ];
                match rustix::event::poll(&mut fds, ts.as_ref()) {
                    Ok(_) => (!fds[0].revents().is_empty(), !fds[1].revents().is_empty()),
                    Err(rustix::io::Errno::INTR) => (false, false),
                    Err(e) => return Err(Error::Io(e.into())),
                }
            };

            if wl_ready {
                match guard.read() {
                    Ok(_) => {}
                    Err(wayland_client::backend::WaylandError::Io(e))
                        if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => return Err(e.into()),
                }
            } else {
                drop(guard);
            }
            if woken {
                // Drain every pending wake byte (the pipe is non-blocking).
                let mut buf = [0u8; 64];
                while matches!(rustix::io::read(&self.wake_rx, &mut buf), Ok(n) if n > 0) {}
            }
            let timed_out = deadline.is_some_and(|d| Instant::now() >= d);
            if woken || timed_out {
                self.queue.dispatch_pending(&mut self.state)?;
                return self.process_pending(opts);
            }
        }
    }

    /// A handle other threads can use to interrupt [`wait_timeout`](Self::wait_timeout).
    pub fn waker(&self) -> Waker {
        Waker(Arc::clone(&self.wake_tx))
    }

    /// Take ownership of `selection`, serving `reps` until something else is copied.
    ///
    /// Representations are also offered under the alias names other apps request:
    /// legacy text types (`UTF8_STRING`, …) and KDE/GTK file-list types.
    pub fn set(&mut self, selection: Selection, reps: Vec<Representation>) -> Result<()> {
        if selection == Selection::Primary && !self.supports_primary() {
            return Err(Error::PrimaryUnsupported);
        }
        let reps = mime::with_aliases(reps);
        let source = self.manager.create_data_source(&self.qh);
        for rep in &reps {
            source.offer(rep.mime.clone());
        }
        source.offer(self.state.own_mime.clone());
        match selection {
            Selection::Clipboard => {
                self.device.set_selection(Some(&source));
                self.state.clipboard_source = Some((source.id(), Instant::now()));
            }
            Selection::Primary => self.device.set_primary_selection(Some(&source)),
        }
        self.state.sources.insert(source.id(), (source, Arc::new(reps)));
        self.conn.flush()?;
        Ok(())
    }

    /// Take `selection` only if it is still empty (prevent-empty refill).
    ///
    /// A round-trip first collects selection changes the compositor already
    /// sent, so a copy made while the refill was being prepared is not
    /// overwritten. Returns whether the selection was set; any changes seen
    /// stay queued for the next [`wait`](Self::wait).
    pub fn set_if_empty(&mut self, selection: Selection, reps: Vec<Representation>) -> Result<bool> {
        self.queue.roundtrip(&mut self.state)?;
        let latest = self.state.pending.iter().rev().find(|(s, _)| *s == selection);
        let empty = match latest {
            Some((_, offer)) => offer.is_none(),
            None => !self.state.occupied.get(&selection).copied().unwrap_or(false),
        };
        if !empty {
            return Ok(false);
        }
        self.set(selection, reps)?;
        Ok(true)
    }

    /// Replace the clipboard with an empty text, unless something new was
    /// copied. Truly empty, clipboard managers would put the old content back;
    /// marked as a secret, they do not store it either.
    pub fn clear(&mut self) -> Result<bool> {
        self.queue.roundtrip(&mut self.state)?;
        if self.state.pending.iter().any(|(s, _)| *s == Selection::Clipboard) {
            return Ok(false);
        }
        let rep = |mime: &str, data: &[u8]| Representation { mime: mime.into(), data: data.into() };
        self.set(Selection::Clipboard, vec![rep("text/plain;charset=utf-8", b""), rep(mime::SECRET_HINT_MIME, b"secret")])?;
        Ok(true)
    }

    /// Number of sources yankit currently serves (for diagnostics).
    pub fn live_sources(&self) -> usize {
        self.state.sources.len()
    }

    fn process_pending(&mut self, opts: &ReadOptions) -> Result<Vec<Event>> {
        let pending = std::mem::take(&mut self.state.pending);

        // Only the latest change per selection matters; older offers are stale.
        let mut latest: Vec<(Selection, Option<ObjectId>)> = Vec::new();
        for (sel, offer) in pending {
            if let Some(slot) = latest.iter_mut().find(|(s, _)| *s == sel) {
                if let Some(old) = slot.1.take() {
                    self.drop_offer(&old);
                }
                slot.1 = offer;
            } else {
                latest.push((sel, offer));
            }
        }

        let mut events = std::mem::take(&mut self.state.reads);
        for (selection, offer_id) in latest {
            self.state.occupied.insert(selection, offer_id.is_some());
            if selection == Selection::Primary && !opts.primary {
                if let Some(id) = offer_id {
                    self.drop_offer(&id);
                }
                continue;
            }
            let Some(id) = offer_id else {
                events.push(Event::Cleared(selection));
                continue;
            };
            let Some(info) = self.state.offers.remove(&id) else {
                tracing::warn!(?selection, "selection names an unknown offer");
                continue;
            };
            let event = self.read_offer(selection, &info, opts);
            info.obj.destroy();
            events.push(event);
        }
        self.conn.flush()?;
        Ok(events)
    }

    /// Dispatch whatever events are available without blocking. Selection
    /// changes are only queued (handled by the next `wait`); source requests
    /// (`send`, `cancelled`) are served immediately.
    fn pump(&mut self) {
        let _ = self.conn.flush();
        if let Some(guard) = self.queue.prepare_read() {
            let readable = {
                let fd = guard.connection_fd();
                let mut fds = [rustix::event::PollFd::new(&fd, rustix::event::PollFlags::IN)];
                let zero = rustix::event::Timespec { tv_sec: 0, tv_nsec: 0 };
                matches!(rustix::event::poll(&mut fds, Some(&zero)), Ok(n) if n > 0)
            };
            if readable {
                let _ = guard.read();
            }
        }
        if let Err(e) = self.queue.dispatch_pending(&mut self.state) {
            tracing::warn!("dispatch while reading an offer failed: {e}");
        }
    }

    fn drop_offer(&mut self, id: &ObjectId) {
        if let Some(info) = self.state.offers.remove(id) {
            info.obj.destroy();
        }
    }

    fn read_offer(&mut self, selection: Selection, info: &OfferInfo, opts: &ReadOptions) -> Event {
        let offered = info.mimes.clone();
        let ignored = |reason| Event::Ignored {
            selection,
            reason,
            offered: offered.clone(),
        };

        if offered.contains(&self.state.own_mime) {
            return ignored(IgnoreReason::OwnSource);
        }
        if offered.iter().any(|m| m == SECRET_HINT_MIME) {
            let hint = self.read_mimes(&info.obj, &[SECRET_HINT_MIME.to_owned()], 64, opts.timeout);
            let is_secret = match hint.0.first() {
                Some(rep) => String::from_utf8_lossy(&rep.data).trim() == "secret",
                // Unreadable hint: err on the side of privacy.
                None => true,
            };
            if is_secret {
                return ignored(IgnoreReason::Secret);
            }
        }

        let wanted = choose_mimes(&offered);
        if wanted.is_empty() {
            return ignored(IgnoreReason::NothingWanted);
        }
        let start = Instant::now();
        let (reps, skipped) = self.read_mimes(&info.obj, &wanted, opts.max_bytes, opts.timeout);
        if reps.is_empty() {
            tracing::debug!(?skipped, "no representation could be read");
            return ignored(IgnoreReason::ReadFailed);
        }
        Event::Captured(Capture {
            selection,
            offered,
            reps,
            skipped,
            read_time: start.elapsed(),
        })
    }

    /// Read several representations of one offer concurrently, bounded by
    /// `max_bytes` each and `timeout` overall.
    fn read_mimes(
        &mut self,
        offer: &Offer,
        mimes: &[String],
        max_bytes: usize,
        timeout: Duration,
    ) -> (Vec<Representation>, Vec<(String, String)>) {
        let (tx, rx) = mpsc::channel::<(usize, std::result::Result<Vec<u8>, String>)>();
        let mut skipped = Vec::new();
        let mut started = 0;

        for (idx, mime) in mimes.iter().enumerate() {
            let (reader, writer) = match std::io::pipe() {
                Ok(p) => p,
                Err(e) => {
                    skipped.push((mime.clone(), format!("pipe: {e}")));
                    continue;
                }
            };
            offer.receive(mime.clone(), writer.as_fd());
            // Our copy of the write end must close, or we never see EOF.
            drop(writer);
            let tx = tx.clone();
            started += 1;
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                let limit = max_bytes as u64 + 1;
                let result = match reader.take(limit).read_to_end(&mut buf) {
                    Ok(_) if buf.len() > max_bytes => Err(format!("larger than {max_bytes} bytes")),
                    Ok(_) => Ok(buf),
                    Err(e) => Err(e.to_string()),
                };
                let _ = tx.send((idx, result));
            });
        }
        drop(tx);
        if let Err(e) = self.conn.flush() {
            tracing::warn!("flush before reading offer failed: {e}");
        }

        // A thread whose source never closes the pipe is left behind; it ends
        // when the source closes it or exits.
        //
        // While waiting, keep dispatching Wayland events: the source may itself
        // be reading a selection *we* own, and serving it needs our event loop.
        // Blocking here would deadlock both sides until the timeout.
        let deadline = Instant::now() + timeout;
        let mut results: Vec<Option<Vec<u8>>> = vec![None; mimes.len()];
        let mut received = 0;
        while received < started {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                break;
            }
            match rx.recv_timeout(remaining.min(Duration::from_millis(5))) {
                Ok((idx, result)) => {
                    received += 1;
                    match result {
                        Ok(data) => results[idx] = Some(data),
                        Err(e) => skipped.push((mimes[idx].clone(), e)),
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => self.pump(),
                Err(mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }

        let mut reps = Vec::new();
        for (idx, data) in results.into_iter().enumerate() {
            match data {
                // An empty text representation is not useful; empty binary may still be.
                Some(data) if !(data.is_empty() && is_text_mime(&mimes[idx])) => {
                    reps.push(Representation {
                        mime: mimes[idx].clone(),
                        data,
                    })
                }
                Some(_) => skipped.push((mimes[idx].clone(), "empty".into())),
                None if !skipped.iter().any(|(m, _)| *m == mimes[idx]) => {
                    skipped.push((mimes[idx].clone(), "timed out".into()))
                }
                None => {}
            }
        }
        (reps, skipped)
    }
}

impl Drop for Clipboard {
    fn drop(&mut self) {
        for (_, (source, _)) in self.state.sources.drain() {
            source.destroy();
        }
        self.device.destroy();
        self.manager.destroy();
        let _ = self.conn.flush();
    }
}

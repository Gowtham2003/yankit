//! Sending key presses to the focused window, to paste into it.
//!
//! Uses KDE's `org_kde_kwin_fake_input`, which Plasma 6.8 offers to every
//! program and older versions only to those named in a desktop file.

use std::os::fd::AsFd;
use std::time::{Duration, Instant};

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_buffer::WlBuffer;
use wayland_client::protocol::wl_compositor::WlCompositor;
use wayland_client::protocol::wl_keyboard::{self, WlKeyboard};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::protocol::wl_seat::WlSeat;
use wayland_client::protocol::wl_surface::WlSurface;
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols::wp::single_pixel_buffer::v1::client::wp_single_pixel_buffer_manager_v1::WpSinglePixelBufferManagerV1;
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_shell_v1::{Layer, ZwlrLayerShellV1};
use wayland_protocols_wlr::layer_shell::v1::client::zwlr_layer_surface_v1::{self, Anchor, KeyboardInteractivity, ZwlrLayerSurfaceV1};

use crate::Error;

/// Between key events: some programs miss changes that come all at once.
const STEP: Duration = Duration::from_millis(2);

struct State;

impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}
delegate_noop!(State: ignore OrgKdeKwinFakeInput);

/// A connection of its own, so that a compositor that refuses does not take
/// the clipboard down with it.
pub struct Keyboard {
    queue: EventQueue<State>,
    input: OrgKdeKwinFakeInput,
}

impl Keyboard {
    /// Fails where the compositor does not let programs send keys.
    pub fn connect() -> Result<Self, Error> {
        let conn = Connection::connect_to_env()?;
        let (globals, mut queue) = registry_queue_init::<State>(&conn)?;
        let input: OrgKdeKwinFakeInput = globals.bind(&queue.handle(), 4..=4, ()).map_err(|_| Error::NoKeyboard)?;
        input.authenticate("yankit".into(), "Paste the chosen clipboard entry".into());
        queue.roundtrip(&mut State)?;
        Ok(Self { queue, input })
    }

    /// Press `keys` (Linux key codes) in order and release them in reverse.
    pub fn chord(&mut self, keys: &[u32]) -> Result<(), Error> {
        self.hold(keys, STEP)
    }

    /// The same, holding them down for `time`.
    pub fn hold(&mut self, keys: &[u32], time: Duration) -> Result<(), Error> {
        for (i, (key, state)) in keys.iter().map(|k| (k, 1)).chain(keys.iter().rev().map(|k| (k, 0))).enumerate() {
            self.input.keyboard_key(*key, state);
            self.queue.roundtrip(&mut State)?;
            std::thread::sleep(if i + 1 == keys.len() { time } else { STEP });
        }
        Ok(())
    }
}

/// Wait until Meta, Ctrl, Alt and Shift are up: keys still held after a
/// shortcut would mix with those of [`Keyboard::chord`]. Only the focused
/// window learns that, so an invisible one takes the focus until then.
/// False if they are still down after `timeout`.
pub fn wait_released(timeout: Duration) -> Result<bool, Error> {
    let conn = Connection::connect_to_env()?;
    let (globals, mut queue) = registry_queue_init::<Focus>(&conn)?;
    let qh = queue.handle();
    let compositor: WlCompositor = globals.bind(&qh, 1..=4, ()).map_err(|_| Error::NoKeyboard)?;
    let shell: ZwlrLayerShellV1 = globals.bind(&qh, 4..=4, ()).map_err(|_| Error::NoKeyboard)?;
    let pixels: WpSinglePixelBufferManagerV1 = globals.bind(&qh, 1..=1, ()).map_err(|_| Error::NoKeyboard)?;
    let seat: WlSeat = globals.bind(&qh, 1..=5, ()).map_err(|_| Error::NoKeyboard)?;
    let _keyboard = seat.get_keyboard(&qh, ());
    let surface = compositor.create_surface(&qh, ());
    let layer = shell.get_layer_surface(&surface, None, Layer::Overlay, "yankit-keys".into(), &qh, ());
    layer.set_size(1, 1);
    layer.set_anchor(Anchor::Top | Anchor::Left);
    layer.set_keyboard_interactivity(KeyboardInteractivity::Exclusive);
    surface.commit();
    let mut focus = Focus { surface, buffer: pixels.create_u32_rgba_buffer(0, 0, 0, 0, &qh, ()), held: None, closed: false };

    let end = Instant::now() + timeout;
    while focus.held != Some(0) && !focus.closed {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            break;
        }
        queue.flush()?;
        let Some(read) = queue.prepare_read() else {
            queue.dispatch_pending(&mut focus)?;
            continue;
        };
        let fd = read.connection_fd();
        let mut fds = [rustix::event::PollFd::from_borrowed_fd(fd.as_fd(), rustix::event::PollFlags::IN)];
        let time = rustix::event::Timespec { tv_sec: left.as_secs() as i64, tv_nsec: left.subsec_nanos().into() };
        match rustix::event::poll(&mut fds, Some(&time)) {
            Ok(n) if n > 0 => {
                read.read()?;
            }
            Ok(_) | Err(rustix::io::Errno::INTR) => drop(read),
            Err(e) => return Err(std::io::Error::from(e).into()),
        }
        queue.dispatch_pending(&mut focus)?;
    }
    layer.destroy();
    focus.surface.destroy();
    queue.roundtrip(&mut focus)?;
    Ok(focus.held == Some(0))
}

struct Focus {
    surface: WlSurface,
    buffer: WlBuffer,
    /// The modifiers that are down, once it is known.
    held: Option<u32>,
    closed: bool,
}

impl Dispatch<WlRegistry, GlobalListContents> for Focus {
    fn event(_: &mut Self, _: &WlRegistry, _: wl_registry::Event, _: &GlobalListContents, _: &Connection, _: &QueueHandle<Self>) {}
}

impl Dispatch<ZwlrLayerSurfaceV1, ()> for Focus {
    fn event(s: &mut Self, layer: &ZwlrLayerSurfaceV1, e: zwlr_layer_surface_v1::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        match e {
            zwlr_layer_surface_v1::Event::Configure { serial, .. } => {
                layer.ack_configure(serial);
                s.surface.attach(Some(&s.buffer), 0, 0);
                s.surface.commit();
            }
            zwlr_layer_surface_v1::Event::Closed => s.closed = true,
            _ => {}
        }
    }
}

impl Dispatch<WlKeyboard, ()> for Focus {
    fn event(s: &mut Self, _: &WlKeyboard, e: wl_keyboard::Event, _: &(), _: &Connection, _: &QueueHandle<Self>) {
        if let wl_keyboard::Event::Modifiers { mods_depressed, .. } = e {
            s.held = Some(mods_depressed);
        }
    }
}

delegate_noop!(Focus: ignore WlCompositor);
delegate_noop!(Focus: ignore WlSurface);
delegate_noop!(Focus: ignore WlBuffer);
delegate_noop!(Focus: ignore WlSeat);
delegate_noop!(Focus: ignore ZwlrLayerShellV1);
delegate_noop!(Focus: ignore WpSinglePixelBufferManagerV1);

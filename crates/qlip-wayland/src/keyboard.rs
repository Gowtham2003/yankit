//! Sending key presses to the focused window, to paste into it.
//!
//! Uses KDE's `org_kde_kwin_fake_input`, which Plasma 6.8 offers to every
//! program and older versions only to those named in a desktop file.

use std::time::Duration;

use wayland_client::globals::{GlobalListContents, registry_queue_init};
use wayland_client::protocol::wl_registry::{self, WlRegistry};
use wayland_client::{Connection, Dispatch, EventQueue, QueueHandle, delegate_noop};
use wayland_protocols_plasma::fake_input::client::org_kde_kwin_fake_input::OrgKdeKwinFakeInput;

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
        input.authenticate("qlip".into(), "Paste the chosen clipboard entry".into());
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

//! Protocol glue. `ext-data-control-v1` and `wlr-data-control-unstable-v1` are
//! structurally identical, so the `Dispatch` impls are generated once by a
//! macro, and small enums give the rest of the crate one type per role.

use std::io::Write;
use std::os::fd::{BorrowedFd, OwnedFd};
use std::sync::Arc;

use wayland_client::globals::GlobalListContents;
use wayland_client::protocol::{wl_registry::WlRegistry, wl_seat::WlSeat};
use wayland_client::{Connection, Dispatch, Proxy, QueueHandle, event_created_child};

use wayland_protocols::ext::data_control::v1::client as ext;
use wayland_protocols_wlr::data_control::v1::client as wlr;

use crate::{OfferInfo, Representation, Selection, State};

macro_rules! either {
    ($self:expr, $x:ident => $body:expr) => {
        match $self {
            Self::Ext($x) => $body,
            Self::Wlr($x) => $body,
        }
    };
}

pub(crate) enum Manager {
    Ext(ext::ext_data_control_manager_v1::ExtDataControlManagerV1),
    Wlr(wlr::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1),
}

pub(crate) enum Device {
    Ext(ext::ext_data_control_device_v1::ExtDataControlDeviceV1),
    Wlr(wlr::zwlr_data_control_device_v1::ZwlrDataControlDeviceV1),
}

pub(crate) enum Offer {
    Ext(ext::ext_data_control_offer_v1::ExtDataControlOfferV1),
    Wlr(wlr::zwlr_data_control_offer_v1::ZwlrDataControlOfferV1),
}

pub(crate) enum Source {
    Ext(ext::ext_data_control_source_v1::ExtDataControlSourceV1),
    Wlr(wlr::zwlr_data_control_source_v1::ZwlrDataControlSourceV1),
}

impl Manager {
    pub fn get_data_device(&self, seat: &WlSeat, qh: &QueueHandle<State>) -> Device {
        match self {
            Self::Ext(m) => Device::Ext(m.get_data_device(seat, qh, ())),
            Self::Wlr(m) => Device::Wlr(m.get_data_device(seat, qh, ())),
        }
    }

    pub fn create_data_source(&self, qh: &QueueHandle<State>) -> Source {
        match self {
            Self::Ext(m) => Source::Ext(m.create_data_source(qh, ())),
            Self::Wlr(m) => Source::Wlr(m.create_data_source(qh, ())),
        }
    }

    pub fn destroy(&self) {
        either!(self, m => m.destroy())
    }
}

impl Device {
    pub fn set_selection(&self, source: Option<&Source>) {
        match (self, source) {
            (Self::Ext(d), Some(Source::Ext(s))) => d.set_selection(Some(s)),
            (Self::Wlr(d), Some(Source::Wlr(s))) => d.set_selection(Some(s)),
            (Self::Ext(d), None) => d.set_selection(None),
            (Self::Wlr(d), None) => d.set_selection(None),
            _ => unreachable!("source and device come from the same manager"),
        }
    }

    pub fn set_primary_selection(&self, source: Option<&Source>) {
        match (self, source) {
            (Self::Ext(d), Some(Source::Ext(s))) => d.set_primary_selection(Some(s)),
            (Self::Wlr(d), Some(Source::Wlr(s))) => d.set_primary_selection(Some(s)),
            (Self::Ext(d), None) => d.set_primary_selection(None),
            (Self::Wlr(d), None) => d.set_primary_selection(None),
            _ => unreachable!("source and device come from the same manager"),
        }
    }

    pub fn destroy(&self) {
        either!(self, d => d.destroy())
    }
}

impl Offer {
    pub fn receive(&self, mime: String, fd: BorrowedFd<'_>) {
        either!(self, o => o.receive(mime, fd))
    }

    pub fn destroy(&self) {
        either!(self, o => o.destroy())
    }
}

impl Source {
    pub fn offer(&self, mime: String) {
        either!(self, s => s.offer(mime))
    }

    pub fn destroy(&self) {
        either!(self, s => s.destroy())
    }

    pub fn id(&self) -> wayland_client::backend::ObjectId {
        either!(self, s => s.id())
    }
}

/// Write one representation to a requesting client without blocking the event loop.
fn serve(state: &mut State, source_id: &wayland_client::backend::ObjectId, mime: String, fd: OwnedFd) {
    let data: Option<Arc<Vec<Representation>>> =
        state.sources.get(source_id).map(|(_, reps)| Arc::clone(reps));
    let Some(reps) = data else {
        return; // unknown source: dropping fd closes the pipe
    };
    if let Some((id, set_at)) = &state.clipboard_source
        && id == source_id && reps.iter().any(|r| r.mime == mime) {
            state.reads.push(crate::Event::Read { after: set_at.elapsed() });
        }
    std::thread::spawn(move || {
        let mut file = std::fs::File::from(fd);
        if let Some(rep) = reps.iter().find(|r| r.mime == mime)
            && let Err(e) = file.write_all(&rep.data) {
                tracing::debug!(%mime, "serving selection failed: {e}");
            }
        // The marker type and unknown types get an empty reply.
    });
}

// Globals with no events we care about.
impl Dispatch<WlRegistry, GlobalListContents> for State {
    fn event(
        _: &mut Self,
        _: &WlRegistry,
        _: <WlRegistry as Proxy>::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

impl Dispatch<WlSeat, ()> for State {
    fn event(
        _: &mut Self,
        _: &WlSeat,
        _: <WlSeat as Proxy>::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}

macro_rules! glue {
    (
        $variant:ident,
        manager = $Manager:ty,
        device = $Device:ty, $dev_mod:path, $data_offer_opcode:path,
        offer = $Offer:ty, $offer_mod:path,
        source = $Source:ty, $src_mod:path $(,)?
    ) => {
        impl Dispatch<$Manager, ()> for State {
            fn event(
                _: &mut Self,
                _: &$Manager,
                _: <$Manager as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
            }
        }

        impl Dispatch<$Device, ()> for State {
            fn event(
                state: &mut Self,
                _: &$Device,
                event: <$Device as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                use $dev_mod as dev;
                match event {
                    dev::Event::DataOffer { id } => {
                        state.offers.insert(
                            id.id(),
                            OfferInfo {
                                obj: Offer::$variant(id),
                                mimes: Vec::new(),
                            },
                        );
                    }
                    dev::Event::Selection { id } => {
                        state.pending.push((Selection::Clipboard, id.map(|o| o.id())));
                    }
                    dev::Event::PrimarySelection { id } => {
                        state.pending.push((Selection::Primary, id.map(|o| o.id())));
                    }
                    dev::Event::Finished => state.finished = true,
                    _ => {}
                }
            }

            event_created_child!(State, $Device, [
                $data_offer_opcode => ($Offer, ()),
            ]);
        }

        impl Dispatch<$Offer, ()> for State {
            fn event(
                state: &mut Self,
                offer: &$Offer,
                event: <$Offer as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                use $offer_mod as off;
                if let off::Event::Offer { mime_type } = event {
                    if let Some(info) = state.offers.get_mut(&offer.id()) {
                        info.mimes.push(mime_type);
                    }
                }
            }
        }

        impl Dispatch<$Source, ()> for State {
            fn event(
                state: &mut Self,
                source: &$Source,
                event: <$Source as Proxy>::Event,
                _: &(),
                _: &Connection,
                _: &QueueHandle<Self>,
            ) {
                use $src_mod as src;
                match event {
                    src::Event::Send { mime_type, fd } => serve(state, &source.id(), mime_type, fd),
                    src::Event::Cancelled => {
                        // Something else took the selection; this source is dead.
                        if let Some((s, _)) = state.sources.remove(&source.id()) {
                            s.destroy();
                        }
                    }
                    _ => {}
                }
            }
        }
    };
}

glue!(
    Ext,
    manager = ext::ext_data_control_manager_v1::ExtDataControlManagerV1,
    device = ext::ext_data_control_device_v1::ExtDataControlDeviceV1,
        ext::ext_data_control_device_v1,
        ext::ext_data_control_device_v1::EVT_DATA_OFFER_OPCODE,
    offer = ext::ext_data_control_offer_v1::ExtDataControlOfferV1,
        ext::ext_data_control_offer_v1,
    source = ext::ext_data_control_source_v1::ExtDataControlSourceV1,
        ext::ext_data_control_source_v1,
);

glue!(
    Wlr,
    manager = wlr::zwlr_data_control_manager_v1::ZwlrDataControlManagerV1,
    device = wlr::zwlr_data_control_device_v1::ZwlrDataControlDeviceV1,
        wlr::zwlr_data_control_device_v1,
        wlr::zwlr_data_control_device_v1::EVT_DATA_OFFER_OPCODE,
    offer = wlr::zwlr_data_control_offer_v1::ZwlrDataControlOfferV1,
        wlr::zwlr_data_control_offer_v1,
    source = wlr::zwlr_data_control_source_v1::ZwlrDataControlSourceV1,
        wlr::zwlr_data_control_source_v1,
);

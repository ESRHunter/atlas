mod compositor;
mod xdg_shell;

use crate::Atlas;

//
// Wl Seat
//

use smithay::input::{Seat, SeatHandler, SeatState};
use smithay::reexports::wayland_server::protocol::wl_surface::WlSurface;
use smithay::reexports::wayland_server::Resource;
use smithay::wayland::output::OutputHandler;
use smithay::wayland::selection::data_device::{
    set_data_device_focus, ClientDndGrabHandler, DataDeviceHandler, DataDeviceState,
    ServerDndGrabHandler,
};
use smithay::wayland::selection::SelectionHandler;
use smithay::{delegate_data_device, delegate_output, delegate_seat};

impl SeatHandler for Atlas {
    type KeyboardFocus = crate::x11::Focus;
    type PointerFocus = WlSurface;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Atlas> {
        &mut self.seat_state
    }

    fn cursor_image(
        &mut self,
        _seat: &Seat<Self>,
        image: smithay::input::pointer::CursorImageStatus,
    ) {
        self.cursor_image = image;
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&crate::x11::Focus>) {
        let dh = &self.display_handle;
        use smithay::wayland::seat::WaylandFocus;
        let client = focused
            .and_then(|f| f.wl_surface())
            .and_then(|s| dh.get_client(s.id()).ok());
        set_primary_focus(dh, seat, client.clone());
        set_data_device_focus(dh, seat, client);
    }
}

delegate_seat!(Atlas);

//
// Wl Data Device
//

use smithay::wayland::selection::{
    primary_selection::*, wlr_data_control::*, SelectionSource, SelectionTarget,
};
impl PrimarySelectionHandler for Atlas {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary
    }
}
impl DataControlHandler for Atlas {
    fn data_control_state(&self) -> &DataControlState {
        &self.clipboard
    }
}
smithay::delegate_primary_selection!(Atlas);
smithay::delegate_data_control!(Atlas);

impl SelectionHandler for Atlas {
    fn new_selection(
        &mut self,
        ty: SelectionTarget,
        source: Option<SelectionSource>,
        _: Seat<Self>,
    ) {
        if let Some(wm) = &mut self.xwm {
            let _ = wm.new_selection(ty, source.map(|s| s.mime_types()));
        }
    }
    fn send_selection(
        &mut self,
        ty: SelectionTarget,
        mime: String,
        fd: std::os::fd::OwnedFd,
        _: Seat<Self>,
        _: &(),
    ) {
        if let Some(wm) = &mut self.xwm {
            let _ = wm.send_selection(ty, mime, fd, self.handle.clone());
        }
    }
    type SelectionUserData = ();
}

impl DataDeviceHandler for Atlas {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl ClientDndGrabHandler for Atlas {}
impl ServerDndGrabHandler for Atlas {}

delegate_data_device!(Atlas);

//
// Wl Output & Xdg Output
//

impl OutputHandler for Atlas {
    fn output_bound(
        &mut self,
        output: smithay::output::Output,
        wl: smithay::reexports::wayland_server::protocol::wl_output::WlOutput,
    ) {
        self.protocols.output_bound(output, wl);
    }
}
delegate_output!(Atlas);

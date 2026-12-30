use crate::{x11::Focus, Atlas};
use smithay::{
    output::Output,
    reexports::wayland_server::{
        delegate_dispatch, delegate_global_dispatch, protocol::wl_output::WlOutput, Client,
        DataInit, Dispatch, DisplayHandle, Resource,
    },
    utils::SERIAL_COUNTER,
    wayland::session_lock::*,
};
use wayland_protocols::ext::session_lock::v1::server::{
    ext_session_lock_manager_v1::ExtSessionLockManagerV1 as Manager,
    ext_session_lock_surface_v1::ExtSessionLockSurfaceV1 as Surface,
    ext_session_lock_v1::{ExtSessionLockV1 as Lock, Request},
};
pub struct ScreenLock {
    manager: SessionLockManagerState,
    owner: Option<Lock>,
    pending: Option<SessionLocker>,
    waiting: Vec<Output>,
    pub surfaces: Vec<(Output, LockSurface)>,
}
impl ScreenLock {
    pub fn new(dh: &DisplayHandle) -> Self {
        Self {
            manager: SessionLockManagerState::new::<Atlas, _>(dh, |_| true),
            owner: None,
            pending: None,
            waiting: vec![],
            surfaces: vec![],
        }
    }
    pub fn presented(&mut self, output: &Output) {
        self.waiting.retain(|o| o != output);
        if self.waiting.is_empty() {
            if let Some(lock) = self.pending.take() {
                lock.lock();
            }
        }
    }
    pub fn surface(&self, output: &Output) -> Option<&LockSurface> {
        self.surfaces
            .iter()
            .find(|(o, s)| o == output && s.alive())
            .map(|(_, s)| s)
    }
}
impl Atlas {
    pub fn locked(&self) -> bool {
        self.screen_lock.owner.is_some()
    }
    pub fn resize_lock(&self, o: &Output) {
        if let Some(s) = self.screen_lock.surface(o) {
            let size = self.space.output_geometry(o).unwrap().size;
            s.with_pending_state(|state| state.size = Some((size.w as u32, size.h as u32).into()));
            s.send_configure();
        }
    }
}
impl SessionLockHandler for Atlas {
    fn lock_state(&mut self) -> &mut SessionLockManagerState {
        &mut self.screen_lock.manager
    }
    fn lock(&mut self, confirmation: SessionLocker) {
        if self.locked() {
            return;
        }
        self.cancel_camera();
        self.screen_lock.owner = Some(confirmation.ext_session_lock().clone());
        self.screen_lock.pending = Some(confirmation);
        self.screen_lock.waiting = self.space.outputs().cloned().collect();
        self.screenshot = None;
        let serial = SERIAL_COUNTER.next_serial();
        let k = self.seat.get_keyboard().unwrap();
        k.unset_grab(self);
        k.set_focus(self, None, serial);
        self.seat.get_pointer().unwrap().unset_grab(self, serial, 0);
        self.refresh_pointer();
        self.places.intercepted.clear();
    }
    fn unlock(&mut self) {
        self.seat
            .get_pointer()
            .unwrap()
            .unset_grab(self, SERIAL_COUNTER.next_serial(), 0);
        self.screen_lock.surfaces.clear();
        self.screen_lock.owner = None;
        self.refocus();
        self.refresh_pointer();
    }
    fn new_surface(&mut self, surface: LockSurface, output: WlOutput) {
        let Some(o) = Output::from_resource(&output) else {
            return;
        };
        if self.screen_lock.surface(&o).is_some() {
            return;
        }
        let Some(view) = self.space.output_geometry(&o) else {
            return;
        };
        surface
            .with_pending_state(|s| s.size = Some((view.size.w as u32, view.size.h as u32).into()));
        let focus = surface.wl_surface().clone();
        let choose = self.screen_lock.surfaces.is_empty() || &o == self.active_output();
        self.screen_lock.surfaces.push((o, surface));
        if choose {
            self.seat.get_keyboard().unwrap().set_focus(
                self,
                Some(Focus::Wayland(focus)),
                SERIAL_COUNTER.next_serial(),
            );
        }
        self.refresh_pointer();
    }
}
delegate_global_dispatch!(Atlas:[Manager:SessionLockManagerGlobalData]=>SessionLockManagerState);
delegate_dispatch!(Atlas:[Manager:()]=>SessionLockManagerState);
delegate_dispatch!(Atlas:[Surface:ExtLockSurfaceUserData]=>SessionLockManagerState);
// Bind every surface and unlock request to the exact accepted lock object.
impl Dispatch<Lock, SessionLockState> for Atlas {
    fn request(
        state: &mut Self,
        client: &Client,
        lock: &Lock,
        request: Request,
        data: &SessionLockState,
        dh: &DisplayHandle,
        init: &mut DataInit<'_, Self>,
    ) {
        if state.screen_lock.owner.as_ref() != Some(lock) && !matches!(request, Request::Destroy) {
            if let Request::GetLockSurface { id, .. } = request {
                init.post_error(id, 0u32, "Inactive lock");
            } else {
                lock.post_error(0u32, "Inactive lock");
            }
            return;
        }
        if matches!(request, Request::UnlockAndDestroy) && state.screen_lock.pending.is_some() {
            lock.post_error(0u32, "Pending lock");
            return;
        }
        <SessionLockManagerState as Dispatch<Lock, SessionLockState, Atlas>>::request(
            state, client, lock, request, data, dh, init,
        );
    }
}

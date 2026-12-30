use crate::Atlas;
use smithay::{
    backend::input::KeyState,
    delegate_xwayland_shell,
    desktop::Window,
    input::{
        keyboard::{KeyboardTarget, KeysymHandle, ModifiersState},
        Seat,
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{IsAlive, Logical, Rectangle, Serial},
    wayland::{
        seat::WaylandFocus,
        selection::{data_device::*, primary_selection::*, SelectionTarget},
        xwayland_shell::{XWaylandShellHandler, XWaylandShellState},
    },
    xwayland::{
        xwm::{Reorder, ResizeEdge, XwmId},
        X11Surface, X11Wm, XWayland, XWaylandEvent, XwmHandler,
    },
};
use std::{borrow::Cow, os::fd::OwnedFd, process::Stdio};

#[derive(Debug, Clone, PartialEq)]
pub enum Focus {
    Wayland(WlSurface),
    X11(X11Surface),
}
impl IsAlive for Focus {
    fn alive(&self) -> bool {
        match self {
            Self::Wayland(w) => w.alive(),
            Self::X11(w) => w.alive(),
        }
    }
}
impl WaylandFocus for Focus {
    fn wl_surface(&self) -> Option<Cow<'_, WlSurface>> {
        match self {
            Self::Wayland(w) => Some(Cow::Borrowed(w)),
            Self::X11(w) => w.wl_surface().map(Cow::Owned),
        }
    }
}

impl Focus {
    pub fn window(w: &Window) -> Self {
        if let Some(x) = w.x11_surface() {
            Self::X11(x.clone())
        } else {
            Self::Wayland(w.toplevel().unwrap().wl_surface().clone())
        }
    }
}
impl KeyboardTarget<Atlas> for Focus {
    fn enter(
        &self,
        seat: &Seat<Atlas>,
        data: &mut Atlas,
        keys: Vec<KeysymHandle<'_>>,
        serial: Serial,
    ) {
        match self {
            Self::Wayland(w) => KeyboardTarget::enter(w, seat, data, keys, serial),
            Self::X11(w) => KeyboardTarget::enter(w, seat, data, keys, serial),
        }
    }
    fn leave(&self, seat: &Seat<Atlas>, data: &mut Atlas, serial: Serial) {
        match self {
            Self::Wayland(w) => KeyboardTarget::leave(w, seat, data, serial),
            Self::X11(w) => KeyboardTarget::leave(w, seat, data, serial),
        }
    }
    fn key(
        &self,
        seat: &Seat<Atlas>,
        data: &mut Atlas,
        key: KeysymHandle<'_>,
        state: KeyState,
        serial: Serial,
        time: u32,
    ) {
        match self {
            Self::Wayland(w) => w.key(seat, data, key, state, serial, time),
            Self::X11(w) => w.key(seat, data, key, state, serial, time),
        }
    }
    fn modifiers(
        &self,
        seat: &Seat<Atlas>,
        data: &mut Atlas,
        mods: ModifiersState,
        serial: Serial,
    ) {
        match self {
            Self::Wayland(w) => w.modifiers(seat, data, mods, serial),
            Self::X11(w) => w.modifiers(seat, data, mods, serial),
        }
    }
}

impl Atlas {
    pub fn start_xwayland(&mut self) -> Result<(), Box<dyn std::error::Error>> {
        let (server, client) = XWayland::spawn(
            &self.display_handle,
            None,
            std::iter::empty::<(String, String)>(),
            true,
            Stdio::null(),
            Stdio::inherit(),
            |_| (),
        )?;
        let number = server.display_number();
        self.handle
            .insert_source(server, move |event, _, state| match event {
                XWaylandEvent::Ready { x11_socket, .. } => {
                    match X11Wm::start_wm(state.handle.clone(), x11_socket, client.clone()) {
                        Ok(wm) => state.xwm = Some(wm),
                        Err(e) => {
                            state.xdisplay = None;
                            eprintln!("XWM: {e}");
                        }
                    }
                }
                XWaylandEvent::Error => {
                    state.xdisplay = None;
                    eprintln!("Ошибка запуска XWayland");
                }
            })?;
        println!("DISPLAY=:{number}");
        self.xdisplay = Some(number);
        Ok(())
    }

    pub fn xwindow(&self, x: &X11Surface) -> Option<Window> {
        self.space
            .elements()
            .chain(self.places.hidden.keys())
            .find(|w| w.x11_surface() == Some(x))
            .cloned()
    }
    fn remove_xwindow(&mut self, x: &X11Surface) {
        if let Some(window) = self.xwindow(x) {
            self.remove_window(window);
        }
    }
}

impl XWaylandShellHandler for Atlas {
    fn xwayland_shell_state(&mut self) -> &mut XWaylandShellState {
        &mut self.xshell
    }
    fn surface_associated(&mut self, _: XwmId, _: WlSurface, surface: X11Surface) {
        if let Some(window) = self.xwindow(&surface) {
            if !surface.is_override_redirect() {
                self.raise_and_focus(&window);
            }
        }
    }
}
delegate_xwayland_shell!(Atlas);

impl XwmHandler for Atlas {
    fn xwm_state(&mut self, _: XwmId) -> &mut X11Wm {
        self.xwm.as_mut().unwrap()
    }
    fn new_window(&mut self, _: XwmId, _: X11Surface) {}
    fn new_override_redirect_window(&mut self, _: XwmId, _: X11Surface) {}
    fn map_window_request(&mut self, _: XwmId, x: X11Surface) {
        if let Err(e) = x.set_mapped(true) {
            eprintln!("X11: {e}");
            return;
        }
        let size = if x.is_popup() || x.is_transient_for().is_some() {
            x.geometry().size
        } else {
            let mut size = (self.config.window_width, self.config.window_height);
            if let Some(max) = x.max_size() {
                if max.w > 0 {
                    size.0 = size.0.min(max.w);
                }
                if max.h > 0 {
                    size.1 = size.1.min(max.h);
                }
            }
            if let Some(min) = x.min_size() {
                size.0 = size.0.max(min.w);
                size.1 = size.1.max(min.h);
            }
            size.into()
        };
        let rect = self.initial_rect(Some(size));
        let _ = x.configure(rect);
        let window = Window::new_x11_window(x);
        self.register(&window);
        self.register_tile(&window, rect);
        self.space.map_element(window.clone(), rect.loc, true);
        if window.wl_surface().is_some() {
            self.raise_and_focus(&window);
        }
    }
    fn mapped_override_redirect_window(&mut self, _: XwmId, x: X11Surface) {
        let loc = x.geometry().loc;
        self.space
            .map_element(Window::new_x11_window(x), loc, false);
    }
    fn unmapped_window(&mut self, _: XwmId, x: X11Surface) {
        self.remove_xwindow(&x);
        if !x.is_override_redirect() {
            let _ = x.set_mapped(false);
        }
    }
    fn destroyed_window(&mut self, _: XwmId, x: X11Surface) {
        self.remove_xwindow(&x);
    }
    fn configure_request(
        &mut self,
        _: XwmId,
        x: X11Surface,
        _: Option<i32>,
        _: Option<i32>,
        w: Option<u32>,
        h: Option<u32>,
        _: Option<Reorder>,
    ) {
        let mut rect = x.geometry();
        if self.xwindow(&x).is_some_and(|win| self.tiled(&win)) {
            let _ = x.configure(rect);
            return;
        }
        if let Some(w) = w {
            rect.size.w = w.clamp(1, 65535) as i32;
        }
        if let Some(h) = h {
            rect.size.h = h.clamp(1, 65535) as i32;
        }
        let _ = x.configure(rect);
    }
    fn configure_notify(
        &mut self,
        _: XwmId,
        x: X11Surface,
        rect: Rectangle<i32, Logical>,
        _: Option<u32>,
    ) {
        if x.is_override_redirect() {
            if let Some(window) = self.xwindow(&x) {
                self.space.map_element(window, rect.loc, false);
            }
        }
    }
    fn maximize_request(&mut self, _: XwmId, x: X11Surface) {
        if let Some(w) = self.xwindow(&x) {
            self.change(&w, crate::windows::Change::Maximize(true), None);
        }
    }
    fn unmaximize_request(&mut self, _: XwmId, x: X11Surface) {
        if let Some(w) = self.xwindow(&x) {
            self.change(&w, crate::windows::Change::Maximize(false), None);
        }
    }
    fn fullscreen_request(&mut self, _: XwmId, x: X11Surface) {
        if let Some(w) = self.xwindow(&x) {
            self.change(&w, crate::windows::Change::Fullscreen(true), None);
        }
    }
    fn unfullscreen_request(&mut self, _: XwmId, x: X11Surface) {
        if let Some(w) = self.xwindow(&x) {
            self.change(&w, crate::windows::Change::Fullscreen(false), None);
        }
    }
    fn minimize_request(&mut self, _: XwmId, x: X11Surface) {
        if let Some(w) = self.xwindow(&x) {
            self.change(&w, crate::windows::Change::Minimize(true), None);
        }
    }
    fn unminimize_request(&mut self, _: XwmId, x: X11Surface) {
        if let Some(w) = self.xwindow(&x) {
            self.change(&w, crate::windows::Change::Minimize(false), None);
        }
    }
    fn move_request(&mut self, _: XwmId, x: X11Surface, _: u32) {
        self.xdrag(&x, None);
    }
    fn resize_request(&mut self, _: XwmId, x: X11Surface, _: u32, edge: ResizeEdge) {
        self.xdrag(&x, Some(edge.into()));
    }
    fn disconnected(&mut self, _: XwmId) {
        self.xdisplay = None;
    }
    fn allow_selection_access(&mut self, id: XwmId, _: SelectionTarget) -> bool {
        self.focused_window()
            .is_some_and(|w| w.x11_surface().is_some_and(|x| x.xwm_id() == Some(id)))
    }
    fn new_selection(&mut self, _: XwmId, ty: SelectionTarget, types: Vec<String>) {
        match ty {
            SelectionTarget::Clipboard => {
                set_data_device_selection(&self.display_handle, &self.seat, types, ())
            }
            SelectionTarget::Primary => {
                set_primary_selection(&self.display_handle, &self.seat, types, ())
            }
        }
    }
    fn send_selection(&mut self, _: XwmId, ty: SelectionTarget, mime: String, fd: OwnedFd) {
        match ty {
            SelectionTarget::Clipboard => {
                let _ = request_data_device_client_selection(&self.seat, mime, fd);
            }
            SelectionTarget::Primary => {
                let _ = request_primary_client_selection(&self.seat, mime, fd);
            }
        }
    }
    fn cleared_selection(&mut self, _: XwmId, ty: SelectionTarget) {
        match ty {
            SelectionTarget::Clipboard
                if current_data_device_selection_userdata(&self.seat).is_some() =>
            {
                clear_data_device_selection(&self.display_handle, &self.seat)
            }
            SelectionTarget::Primary
                if current_primary_selection_userdata(&self.seat).is_some() =>
            {
                clear_primary_selection(&self.display_handle, &self.seat)
            }
            _ => {}
        }
    }
}

impl From<ResizeEdge> for crate::grabs::resize_grab::ResizeEdge {
    fn from(edge: ResizeEdge) -> Self {
        match edge {
            ResizeEdge::Top => Self::TOP,
            ResizeEdge::Bottom => Self::BOTTOM,
            ResizeEdge::Left => Self::LEFT,
            ResizeEdge::Right => Self::RIGHT,
            ResizeEdge::TopLeft => Self::TOP_LEFT,
            ResizeEdge::TopRight => Self::TOP_RIGHT,
            ResizeEdge::BottomLeft => Self::BOTTOM_LEFT,
            ResizeEdge::BottomRight => Self::BOTTOM_RIGHT,
        }
    }
}

use crate::{x11::Focus, Atlas};
use smithay::{
    desktop::{layer_map_for_output, LayerSurface, WindowSurfaceType},
    output::Output,
    reexports::wayland_server::protocol::{wl_output::WlOutput, wl_surface::WlSurface},
    utils::{Logical, Point, SERIAL_COUNTER},
    wayland::shell::wlr_layer::{
        Layer, LayerSurface as ShellSurface, WlrLayerShellHandler, WlrLayerShellState,
    },
};
impl WlrLayerShellHandler for Atlas {
    fn shell_state(&mut self) -> &mut WlrLayerShellState {
        &mut self.layers
    }
    fn new_layer_surface(
        &mut self,
        surface: ShellSurface,
        target: Option<WlOutput>,
        _: Layer,
        namespace: String,
    ) {
        let output = target
            .as_ref()
            .and_then(Output::from_resource)
            .unwrap_or_else(|| self.active_output().clone());
        let layer = LayerSurface::new(surface.clone(), namespace);
        if layer_map_for_output(&output).map_layer(&layer).is_err() {
            surface.send_close();
        }
    }
    fn new_popup(
        &mut self,
        parent: ShellSurface,
        popup: smithay::wayland::shell::xdg::PopupSurface,
    ) {
        for output in self.space.outputs() {
            let map = layer_map_for_output(output);
            if let Some(area) = map
                .layer_for_surface(parent.wl_surface(), WindowSurfaceType::TOPLEVEL)
                .and_then(|layer| map.layer_geometry(layer))
            {
                let mut target = self.space.output_geometry(output).unwrap();
                target.loc = Point::from((0, 0)) - area.loc;
                popup.with_pending_state(|state| {
                    state.geometry = state.positioner.get_unconstrained_geometry(target);
                });
                break;
            }
        }
        // XdgShellHandler already tracks the popup until its first commit.
    }

    fn layer_destroyed(&mut self, surface: ShellSurface) {
        for o in self.space.outputs() {
            let mut map = layer_map_for_output(o);
            let found = map
                .layers()
                .find(|l| l.layer_surface() == &surface)
                .cloned();
            if let Some(layer) = found {
                map.unmap_layer(&layer);
                break;
            }
        }
        self.restore_layer_focus(surface.wl_surface());
    }
}
smithay::delegate_layer_shell!(Atlas);

impl Atlas {
    fn restore_layer_focus(&mut self, surface: &WlSurface) {
        if self.locked() {
            return;
        }
        let keyboard = self.seat.get_keyboard().unwrap();
        if keyboard.current_focus() == Some(Focus::Wayland(surface.clone())) {
            let next = self
                .space
                .elements()
                .rev()
                .find(|w| !w.x11_surface().is_some_and(|x| x.is_override_redirect()))
                .cloned();
            if let Some(window) = next {
                self.raise_and_focus(&window);
            } else {
                keyboard.set_focus(self, None, SERIAL_COUNTER.next_serial());
            }
        }
    }
    pub fn layer_commit(&mut self, surface: &WlSurface) {
        let mut focus = false;
        let mut release = false;
        for o in self.space.outputs() {
            let mut map = layer_map_for_output(o);
            if let Some(layer) = map
                .layer_for_surface(surface, WindowSurfaceType::TOPLEVEL)
                .cloned()
            {
                map.arrange();
                layer.layer_surface().send_pending_configure();
                use smithay::wayland::shell::wlr_layer::{
                    KeyboardInteractivity, LayerSurfaceCachedState,
                };
                release = layer.bbox().is_empty() || !layer.can_receive_keyboard_focus();
                focus = !release
                    && smithay::wayland::compositor::with_states(surface, |states| {
                        states
                            .cached_state
                            .get::<LayerSurfaceCachedState>()
                            .current()
                            .keyboard_interactivity
                            == KeyboardInteractivity::Exclusive
                    });
                break;
            }
        }
        if self.locked() {
            return;
        }
        if release {
            self.restore_layer_focus(surface);
        } else if focus {
            self.seat.get_keyboard().unwrap().set_focus(
                self,
                Some(Focus::Wayland(surface.clone())),
                SERIAL_COUNTER.next_serial(),
            );
        }
    }

    pub fn layer_at(
        &self,
        pos: Point<f64, Logical>,
        layers: [Layer; 2],
    ) -> Option<(WlSurface, Point<f64, Logical>)> {
        let output = self.space.outputs().find(|o| {
            self.space
                .output_geometry(o)
                .unwrap()
                .to_f64()
                .contains(pos)
        })?;
        let origin = self.space.output_geometry(output)?.loc;
        let fullscreen = self.fullscreen_on(output).is_some();
        let map = layer_map_for_output(output);
        for kind in layers {
            if fullscreen && kind != Layer::Overlay {
                continue;
            }
            if let Some(layer) = map.layer_under(kind, pos - origin.to_f64()) {
                let offset = map.layer_geometry(layer)?.loc + origin;
                if let Some((surface, loc)) =
                    layer.surface_under(pos - offset.to_f64(), WindowSurfaceType::ALL)
                {
                    return Some((surface, (offset + loc).to_f64()));
                }
            }
        }
        None
    }
}

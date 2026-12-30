use crate::Atlas;
use smithay::{
    backend::renderer::element::{
        solid::{SolidColorBuffer, SolidColorRenderElement},
        Kind,
    },
    output::Output,
};
use std::time::Duration;

impl Atlas {
    pub fn prepare_frame(&mut self) {
        self.space.refresh();
        self.places.prune();
        self.check_shell();
        if !self.locked() {
            self.reflow();
        }
        self.update_protocols();
        self.children
            .retain_mut(|child| matches!(child.try_wait(), Ok(None)));
    }

    pub fn finish_frame(&mut self, output: &Output) {
        if self.locked() {
            if let Some(s) = self.screen_lock.surface(output) {
                smithay::desktop::utils::send_frames_surface_tree(
                    s.wl_surface(),
                    output,
                    self.start_time.elapsed(),
                    Some(Duration::ZERO),
                    |_, _| Some(output.clone()),
                );
            }
            return;
        }
        for window in self.space.elements() {
            let outputs = self.space.outputs_for_element(window);
            if !outputs.is_empty() && !outputs.contains(output) {
                continue;
            }
            window.send_frame(
                output,
                self.start_time.elapsed(),
                Some(Duration::ZERO),
                |_, _| Some(output.clone()),
            );
        }
        for layer in smithay::desktop::layer_map_for_output(output).layers() {
            layer.send_frame(
                output,
                self.start_time.elapsed(),
                Some(Duration::ZERO),
                |_, _| Some(output.clone()),
            );
        }
        self.popups.cleanup();
    }
}

pub fn focus_border(state: &Atlas, output: &Output) -> Vec<SolidColorRenderElement> {
    let thickness = state.config.border;
    let Some(mut rect) = state
        .focused_window()
        .and_then(|w| state.space.element_geometry(&w))
    else {
        return Vec::new();
    };
    if thickness == 0 || rect.size.w <= 0 || rect.size.h <= 0 {
        return Vec::new();
    }
    rect.loc -= state.space.output_geometry(output).unwrap().loc;
    let rect = rect.to_physical_precise_round(output.current_scale().fractional_scale());
    let (x, y, w, h) = (rect.loc.x, rect.loc.y, rect.size.w, rect.size.h);
    // Custom elements render above Smithay layers. Clip the outline behind shell UI.
    use smithay::{utils::Rectangle, wayland::shell::wlr_layer::Layer};
    let layers = smithay::desktop::layer_map_for_output(output);
    let covers: Vec<_> = layers
        .layers_on(Layer::Top)
        .chain(layers.layers_on(Layer::Overlay))
        .filter_map(|layer| layers.layer_geometry(layer))
        .filter(|area| !area.is_empty())
        .map(|area| area.to_physical_precise_round(output.current_scale().fractional_scale()))
        .collect();
    let t = thickness;
    [
        (x - t, y - t, w + 2 * t, t),
        (x - t, y + h, w + 2 * t, t),
        (x - t, y, t, h),
        (x + w, y, t, h),
    ]
    .into_iter()
    .flat_map(|(x, y, w, h)| {
        Rectangle::new((x, y).into(), (w, h).into()).subtract_rects(covers.iter().copied())
    })
    .map(|part| {
        let (x, y, w, h) = (part.loc.x, part.loc.y, part.size.w, part.size.h);
        let buffer = SolidColorBuffer::new((w, h), state.config.accent);
        SolidColorRenderElement::from_buffer(&buffer, (x, y), 1., 1., Kind::Unspecified)
    })
    .collect()
}

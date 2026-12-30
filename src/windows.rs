use crate::{places::Action, Atlas};
use smithay::{
    desktop::Window,
    output::Output,
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State,
    utils::{Logical, Rectangle, SERIAL_COUNTER},
    wayland::shell::xdg::ToplevelSurface,
};
pub type Rect = Rectangle<i32, Logical>;

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub struct Mode {
    pub minimized: bool,
    pub maximized: bool,
    pub fullscreen: bool,
    normal: Option<Rect>,
    // Desktop coordinates of the output when the window was maximized.
    anchor: Option<smithay::utils::Point<i32, Logical>>,
}
#[derive(Clone, Copy)]
pub enum Change {
    Minimize(bool),
    Maximize(bool),
    Fullscreen(bool),
    Restore,
}
impl Mode {
    pub fn sized(self) -> bool {
        self.maximized || self.fullscreen
    }
    fn change(&mut self, change: Change, current: Rect) -> Option<Rect> {
        let was = self.sized();
        match change {
            Change::Minimize(v) => self.minimized = v,
            Change::Maximize(v) => self.maximized = v,
            Change::Fullscreen(v) => self.fullscreen = v,
            Change::Restore => {
                self.minimized = false;
                self.fullscreen = false;
                self.maximized = false;
            }
        }
        if !was && self.sized() {
            self.normal = Some(current);
        }
        if was && !self.sized() {
            self.normal.take()
        } else {
            None
        }
    }
}
impl Atlas {
    pub fn initial_rect(&self, requested: Option<smithay::utils::Size<i32, Logical>>) -> Rect {
        let view = self.work_area(self.active_output());
        let cfg = &self.config;
        let size = requested.unwrap_or_else(|| (cfg.window_width, cfg.window_height).into());
        let offset = (self.space.elements().len() % 6) as i32 * cfg.cascade;
        let axis = |available: i32, wanted: i32| {
            let margin = cfg.border.min((available - 1).max(0) / 2);
            let usable = (available - 2 * margin).max(1);
            let length = wanted.clamp(1, usable);
            (margin + offset % (usable - length + 1), length)
        };
        let (x, width) = axis(view.size.w, size.w);
        let (y, height) = axis(view.size.h, size.h);
        Rect::new(
            view.loc + smithay::utils::Point::from((x, y)),
            (width, height).into(),
        )
    }

    pub fn mode(&self, w: &Window) -> Mode {
        self.places.modes.get(w).copied().unwrap_or_default()
    }
    pub fn desktop(&self, w: &Window) -> Option<usize> {
        self.places.groups.iter().position(|g| g.contains(w))
    }
    pub fn register(&mut self, w: &Window) {
        self.places.groups[self.places.active.unwrap()].push(w.clone());
    }
    pub fn geometry(&self, w: &Window) -> Option<Rect> {
        self.space
            .element_geometry(w)
            .or_else(|| self.places.hidden.get(w).copied())
    }
    fn hide(&mut self, w: &Window) {
        if let Some(mut rect) = self.space.element_geometry(w) {
            if rect.is_empty() {
                rect.size = (self.config.window_width, self.config.window_height).into();
            }
            self.places.hidden.insert(w.clone(), rect);
            w.set_activated(false);
            if let Some(t) = w.toplevel() {
                if t.is_initial_configure_sent() {
                    t.send_pending_configure();
                } else {
                    t.send_configure();
                }
            }
            self.space.unmap_elem(w);
        }
    }
    fn show(&mut self, w: &Window) {
        if self.mode(w).minimized || self.desktop(w) != self.places.active {
            return;
        }
        if let Some(rect) = self.places.hidden.remove(w) {
            self.space.map_element(w.clone(), rect.loc, false);
        }
    }
    pub fn refocus(&mut self) {
        if self.locked() {
            return;
        }
        let next = self
            .space
            .elements()
            .rev()
            .find(|w| !w.x11_surface().is_some_and(|x| x.is_override_redirect()))
            .cloned();
        if let Some(w) = next {
            self.raise_and_focus(&w)
        } else {
            self.seat
                .get_keyboard()
                .unwrap()
                .set_focus(self, None, SERIAL_COUNTER.next_serial());
        }
    }
    pub fn switch_desktop(&mut self, i: usize) {
        if i >= 9 || self.places.active == Some(i) || self.locked() {
            return;
        }
        let old = self.places.active.unwrap();
        self.places.last = old;
        let first = self.space.outputs().next().unwrap().clone();
        let pointer = self.seat.get_pointer().unwrap();
        let current = pointer.current_location();
        let active = self.output_at(current).clone();
        let scale = first.current_scale().fractional_scale();
        let offset =
            (current - self.space.output_geometry(&active).unwrap().loc.to_f64()).upscale(scale);
        let (origin, zoom) = if self.layout() == crate::tiling::Layout::Floating {
            self.places.views[old] = Some((self.space.output_geometry(&first).unwrap().loc, scale));
            self.places.views[i].unwrap_or(((0, 0).into(), 1.))
        } else {
            ((0, 0).into(), 1.)
        };
        let stack: Vec<_> = self.space.elements().cloned().collect();
        for w in &stack {
            self.hide(w);
        }
        let mut group = self.places.groups[old].clone();
        group.sort_by_key(|w| stack.iter().position(|v| v == w));
        self.places.groups[old] = group;
        self.places.active = Some(i);
        crate::outputs::position_outputs(&mut self.space, &first, origin, zoom);
        for w in self.places.groups[i].clone() {
            self.show(&w);
        }
        self.refocus();
        let location =
            self.space.output_geometry(&active).unwrap().loc.to_f64() + offset.downscale(zoom);
        pointer.motion(
            self,
            self.surface_under(location),
            &smithay::input::pointer::MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time: self.start_time.elapsed().as_millis() as u32,
            },
        );
        pointer.frame(self);
    }
    pub fn refresh_pointer(&mut self) {
        let ptr = self.seat.get_pointer().unwrap();
        let location = ptr.current_location();
        ptr.motion(
            self,
            self.surface_under(location),
            &smithay::input::pointer::MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time: self.start_time.elapsed().as_millis() as u32,
            },
        );
        ptr.frame(self);
    }
    pub fn transfer(&mut self, w: &Window, i: usize) {
        if i >= 9 || self.locked() {
            return;
        }
        let Some(old) = self.desktop(w) else { return };
        if old == i {
            return;
        }
        let focused = self.focused_window().as_ref() == Some(w);
        self.forget_tile(w, true);
        self.places.groups[old].retain(|v| v != w);
        self.places.groups[i].push(w.clone());
        self.hide(w);
        let source = self.places.views[old].map(|v| v.0).unwrap_or_default();
        let target = self.places.views[i].map(|v| v.0).unwrap_or_default();
        let source = if self.places.active == Some(old) {
            self.space
                .output_geometry(self.space.outputs().next().unwrap())
                .unwrap()
                .loc
        } else {
            source
        };
        let offset = if self.layout() == crate::tiling::Layout::Floating {
            target - source
        } else {
            (0, 0).into()
        };
        if let Some(r) = self.places.hidden.get_mut(w) {
            r.loc += offset;
        }
        if let Some(mode) = self.places.modes.get_mut(w) {
            if let Some(r) = mode.normal.as_mut() {
                r.loc += offset;
            }
            if let Some(anchor) = mode.anchor.as_mut() {
                *anchor += offset;
            }
        }
        self.show(w);
        if focused {
            self.refocus();
        }
        self.refresh_pointer();
    }
    pub fn activate(&mut self, w: &Window) {
        if self.locked() {
            return;
        }
        if let Some(i) = self.desktop(w) {
            self.switch_desktop(i);
        }
        if self.mode(w).minimized {
            self.change(w, Change::Minimize(false), None);
        }
        self.navigate(
            Action::Focus(w.clone()),
            self.start_time.elapsed().as_millis() as u32,
        );
    }
    pub fn xdg_change(&mut self, t: ToplevelSurface, c: Change, o: Option<Output>) {
        let w = self
            .places
            .groups
            .iter()
            .flatten()
            .find(|w| w.toplevel() == Some(&t))
            .cloned();
        if let Some(w) = w {
            self.change(&w, c, o);
        }
    }
    pub fn change(&mut self, w: &Window, c: Change, output: Option<Output>) {
        let Some(mut current) = self.geometry(w) else {
            return;
        };
        if current.is_empty() {
            current.size = (self.config.window_width, self.config.window_height).into();
        }
        let focused = self.focused_window().as_ref() == Some(w);
        let mut mode = self.mode(w);
        let restore = mode.change(c, current);
        let out = output.unwrap_or_else(|| {
            self.space
                .outputs_for_element(w)
                .into_iter()
                .next()
                .unwrap_or_else(|| self.active_output().clone())
        });
        if !mode.maximized {
            mode.anchor = None;
        } else if mode.anchor.is_none() || matches!(c, Change::Maximize(true)) {
            mode.anchor = self.space.output_geometry(&out).map(|view| view.loc);
        }
        self.places.modes.insert(w.clone(), mode);
        let target = if mode.fullscreen {
            self.space.output_geometry(&out)
        } else if mode.maximized {
            Some(self.maximized_area(&out, mode))
        } else {
            restore
        };
        if let Some(t) = w.toplevel() {
            t.with_pending_state(|s| {
                for (flag, value) in [
                    (State::Maximized, mode.maximized),
                    (State::Fullscreen, mode.fullscreen),
                    (State::Suspended, mode.minimized),
                ] {
                    if value {
                        s.states.set(flag);
                    } else {
                        s.states.unset(flag);
                    }
                }
                if let Some(r) = target {
                    s.size = Some(r.size);
                }
            });
            if t.is_initial_configure_sent() {
                t.send_configure();
            }
        } else if let Some(x) = w.x11_surface() {
            let _ = x.set_maximized(mode.maximized);
            let _ = x.set_fullscreen(mode.fullscreen);
            let _ = x.set_suspended(mode.minimized);
            if let Some(rect) = target {
                let _ = x.configure(rect);
            }
        }
        if mode.minimized {
            self.hide(w);
            if focused {
                self.refocus();
            }
        } else {
            self.show(w);
        }
        if let Some(r) = target {
            if let Some(hidden) = self.places.hidden.get_mut(w) {
                *hidden = r;
            } else {
                self.space.map_element(w.clone(), r.loc, false);
            }
        }
        if !mode.minimized
            && self.desktop(w) == self.places.active
            && !matches!(c, Change::Fullscreen(false) | Change::Maximize(false))
        {
            self.raise_and_focus(w);
        }
        if !self.locked() {
            self.refresh_pointer();
        }
    }
    fn maximized_area(&self, out: &Output, mode: Mode) -> Rect {
        let mut area = self.work_area(out);
        if self.layout() == crate::tiling::Layout::Floating {
            if let Some(anchor) = mode.anchor {
                area.loc += anchor - self.space.output_geometry(out).unwrap().loc;
            }
        }
        area
    }
    pub fn reflow(&mut self) {
        self.tile_windows();
        let sized: Vec<_> = self
            .space
            .elements()
            .filter(|w| self.mode(w).sized())
            .cloned()
            .collect();
        for w in sized {
            let Some(o) = self.space.outputs_for_element(&w).into_iter().next() else {
                continue;
            };
            let target = if self.mode(&w).fullscreen {
                self.space.output_geometry(&o).unwrap()
            } else {
                self.maximized_area(&o, self.mode(&w))
            };
            if self.space.element_location(&w) != Some(target.loc) {
                self.move_window(w.clone(), target.loc);
            }
            if let Some(t) = w.toplevel() {
                t.with_pending_state(|s| s.size = Some(target.size));
                if t.is_initial_configure_sent() {
                    t.send_pending_configure();
                }
            } else if let Some(x) = w.x11_surface() {
                if x.geometry() != target {
                    let _ = x.configure(target);
                }
            }
        }
    }
    pub fn fullscreen_on(&self, o: &Output) -> Option<Window> {
        self.space
            .elements()
            .rev()
            .find(|w| {
                self.space.outputs_for_element(w).contains(o)
                    && !w.x11_surface().is_some_and(|x| x.is_override_redirect())
            })
            .filter(|w| self.mode(w).fullscreen)
            .cloned()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn nested_states_restore() {
        let mut m = Mode::default();
        let normal = Rect::new((30, 45).into(), (500, 400).into());
        let big = Rect::from_size((900, 700).into());
        m.change(Change::Maximize(true), normal);
        m.change(Change::Fullscreen(true), big);
        m.change(Change::Minimize(true), big);
        m.change(Change::Minimize(false), big);
        assert!(m.change(Change::Fullscreen(false), big).is_none());
        assert!(m.maximized);
        assert_eq!(m.change(Change::Restore, big), Some(normal));
        assert_eq!(m, Mode::default());
    }
}

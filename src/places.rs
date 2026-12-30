use smithay::{
    desktop::Window,
    input::{keyboard::Keycode, pointer::MotionEvent},
    utils::{IsAlive, Logical, Point, Rectangle, Size, SERIAL_COUNTER},
};
use std::collections::HashSet;

use crate::Atlas;

#[derive(Default)]
pub struct Places {
    pub desktops: [crate::tiling::Desktop; 9],
    pub active: Option<usize>,
    pub groups: [Vec<Window>; 9],
    pub last: usize,
    pub modes: std::collections::HashMap<Window, crate::windows::Mode>,
    pub hidden: std::collections::HashMap<Window, crate::windows::Rect>,
    previous: [Option<(Point<i32, Logical>, f64)>; 9],
    pub views: [Option<(Point<i32, Logical>, f64)>; 9],
    pub absolute_sample: Option<Point<f64, Logical>>,
    pub pan_remainder: Option<Point<f64, Logical>>,
    pub pinch_start: Option<f64>,
    pub column_scroll: f64,
    pub intercepted: HashSet<Keycode>,
}

#[derive(Clone)]
pub enum Action {
    Language,
    Screenshot,
    Minimize,
    Maximize,
    Fullscreen,
    Restore,
    PreviousDesktop,
    Send(i32),
    Close,
    Next,
    Column(i32),
    Focus(Window),
    Run(String),
    Quit,
    Reload,
    Zoom(i32),
    ZoomTo(f64),
    Overview,
    Toggle(usize),
    Visit(usize),
    Back,
    Pan(i32, i32),
    Move(i32, i32),
}

fn fit(width: i32, height: i32, bounds: Size<i32, Logical>) -> f64 {
    let horizontal = width as f64 / (bounds.w as f64 + 48.);
    let vertical = height as f64 / (bounds.h as f64 + 48.);
    horizontal.min(vertical).clamp(0.05, 1.)
}

fn origin(bounds: Rectangle<i32, Logical>, screen: Size<i32, Logical>) -> Point<i32, Logical> {
    bounds.loc
        + Point::from((
            (bounds.size.w - screen.w) / 2,
            (bounds.size.h - screen.h) / 2,
        ))
}

impl Atlas {
    pub fn focused_window(&self) -> Option<Window> {
        let surface = self.seat.get_keyboard()?.current_focus()?;
        self.space
            .elements()
            .find(|w| crate::x11::Focus::window(w) == surface)
            .cloned()
    }

    pub fn navigate(&mut self, action: Action, time: u32) {
        let pointer = self.seat.get_pointer().unwrap();
        if self.locked() || pointer.is_grabbed() {
            return;
        }
        let output = self.active_output().clone();
        let view = self.space.output_geometry(&output).unwrap();

        let mut focus = None;
        let scale = output.current_scale().fractional_scale();
        let physical = output.current_mode().unwrap().size;
        let mut new_scale = scale;
        let visible = |zoom: f64| physical.to_f64().to_logical(zoom).to_i32_round();
        if matches!(
            action,
            Action::Pan(..)
                | Action::Move(..)
                | Action::Zoom(..)
                | Action::ZoomTo(..)
                | Action::Overview
                | Action::Back
        ) && (self.fullscreen_on(&output).is_some()
            || (self.layout() != crate::tiling::Layout::Floating
                && !matches!(action, Action::Move(..))))
        {
            return;
        }
        let destination = match action {
            Action::Language => {
                return self
                    .seat
                    .get_keyboard()
                    .unwrap()
                    .with_xkb_state(self, |mut ctx| ctx.cycle_next_layout())
            }
            Action::PreviousDesktop => return self.switch_desktop(self.places.last),
            Action::Minimize | Action::Maximize | Action::Fullscreen | Action::Restore => {
                use crate::windows::Change;
                if let Some(w) = self.focused_window() {
                    let m = self.mode(&w);
                    self.change(
                        &w,
                        match action {
                            Action::Minimize => Change::Minimize(true),
                            Action::Maximize => Change::Maximize(!m.maximized),
                            Action::Fullscreen => Change::Fullscreen(!m.fullscreen),
                            _ => Change::Restore,
                        },
                        None,
                    );
                } else if matches!(action, Action::Restore) {
                    let w = self.places.groups[self.places.active.unwrap()]
                        .last()
                        .cloned();
                    if let Some(w) = w {
                        self.activate(&w);
                    }
                }
                return;
            }
            Action::Screenshot => {
                self.screenshot = Some(output);
                return;
            }
            Action::Send(direction) => {
                let Some(window) = self.focused_window() else {
                    return;
                };
                let outputs: Vec<_> = self.space.outputs().collect();
                if outputs.len() < 2 {
                    return;
                }
                let bounds = self.space.element_geometry(&window).unwrap();
                let index = outputs
                    .iter()
                    .position(|o| {
                        self.space.output_geometry(o).unwrap().to_f64().contains(
                            bounds.loc.to_f64()
                                + smithay::utils::Point::from((
                                    bounds.size.w as f64 / 2.,
                                    bounds.size.h as f64 / 2.,
                                )),
                        )
                    })
                    .unwrap_or(0);
                let next = (index as i32 + direction).rem_euclid(outputs.len() as i32) as usize;
                if self.tiled(&window) {
                    return self.send_tile(&window, outputs[next].clone());
                }
                let target = self.space.output_geometry(outputs[next]).unwrap();
                self.move_window(window, origin(target, bounds.size));
                view.loc
            }
            Action::Run(name) => return self.launch(&name),
            Action::Reload => {
                let _ = self.reload();
                return;
            }
            Action::Quit => return self.loop_signal.stop(),
            Action::Close => {
                if let Some(window) = self.focused_window() {
                    if let Some(x) = window.x11_surface() {
                        let _ = x.close();
                    } else if let Some(top) = window.toplevel() {
                        top.send_close();
                    }
                }
                return;
            }
            Action::Focus(window) => {
                let Some(bounds) = self.space.element_geometry(&window) else {
                    return;
                };
                if self.layout() != crate::tiling::Layout::Floating || view.overlaps(bounds) {
                    self.raise_and_focus(&window);
                    return;
                }
                focus = Some(window);
                origin(bounds, view.size)
            }
            Action::Column(direction) => return self.focus_column(direction),
            Action::Next => {
                let Some(window) = self
                    .space
                    .elements()
                    .find(|w| !w.x11_surface().is_some_and(|x| x.is_override_redirect()))
                    .cloned()
                else {
                    return;
                };
                let bounds = self.space.element_geometry(&window).unwrap();
                if self.layout() != crate::tiling::Layout::Floating {
                    return self.raise_and_focus(&window);
                }
                focus = Some(window);
                origin(bounds, view.size)
            }
            Action::ZoomTo(target) => {
                if !target.is_finite() || target <= 0. {
                    return;
                }
                new_scale = target.clamp(0.05, 4.);
                let offset = pointer.current_location() - view.loc.to_f64();
                (pointer.current_location() - offset.upscale(scale / new_scale)).to_i32_round()
            }
            Action::Zoom(step) => {
                new_scale = if step == 0 {
                    1.0
                } else {
                    (scale * self.config.zoom_step.powi(step)).clamp(0.05, 4.)
                };
                origin(view, visible(new_scale))
            }
            Action::Toggle(slot) => {
                let Some(window) = self.focused_window() else {
                    return;
                };
                return self.transfer(&window, slot);
            }
            Action::Visit(i) => return self.switch_desktop(i),
            Action::Overview => {
                let mut members = self.space.elements().rev().peekable();
                focus = members.peek().cloned().cloned();
                let Some(bounds) = members
                    .filter_map(|w| self.space.element_geometry(w))
                    .reduce(Rectangle::merge)
                else {
                    return;
                };
                self.places.previous[self.places.active.unwrap()] = Some((view.loc, scale));
                new_scale = fit(physical.w, physical.h, bounds.size);
                origin(bounds, visible(new_scale))
            }
            Action::Back => {
                let Some((loc, zoom)) = self.places.previous[self.places.active.unwrap()] else {
                    return;
                };
                self.places.previous[self.places.active.unwrap()] = Some((view.loc, scale));
                new_scale = zoom;
                loc
            }
            Action::Move(x, y) => {
                let Some(window) = self.focused_window() else {
                    return;
                };
                if self.tiled(&window) {
                    return self.swap_tile(&window, Some((x, y)), None);
                }
                let loc = self.space.element_location(&window).unwrap();
                self.move_window(
                    window,
                    loc + Point::from((x * self.config.move_step, y * self.config.move_step)),
                );
                view.loc
            }
            Action::Pan(x, y) => {
                view.loc
                    + Point::from((
                        x * view.size.w * self.config.pan_percent / 100,
                        y * view.size.h * self.config.pan_percent / 100,
                    ))
            }
        };

        // Keep the pointer stationary on the physical screen as the view moves.
        let offset = pointer.current_location() - view.loc.to_f64();
        let location = destination.to_f64() + offset.upscale(scale / new_scale);
        if new_scale != scale || destination != view.loc {
            crate::outputs::position_outputs(&mut self.space, &output, destination, new_scale);
        }
        let serial = SERIAL_COUNTER.next_serial();
        if let Some(window) = focus {
            self.raise_and_focus(&window);
        }
        pointer.motion(
            self,
            self.surface_under(location),
            &MotionEvent {
                location,
                serial,
                time,
            },
        );
        pointer.frame(self);
    }
}

impl Places {
    pub fn initial() -> Self {
        Self {
            active: Some(0),
            ..Default::default()
        }
    }
    pub fn prune(&mut self) {
        for group in &mut self.groups {
            group.retain(|window| window.alive());
        }
        self.hidden.retain(|w, _| w.alive());
        self.modes.retain(|w, _| w.alive());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_uses_limiting_axis() {
        assert_eq!(fit(800, 600, (1552, 500).into()), 0.5);
        assert_eq!(fit(800, 600, (300, 1152).into()), 0.5);
        assert_eq!(fit(800, 600, (300, 200).into()), 1.);
    }

    #[test]
    fn follows_members_after_move_and_close() {
        let screen = (800, 600).into();
        let editor = Rectangle::new((-500, 100).into(), (400, 300).into());
        let mut terminal = Rectangle::new((-100, 100).into(), (200, 300).into());
        assert_eq!(origin(editor.merge(terminal), screen), (-600, -50).into());
        terminal.loc.x += 400;
        assert_eq!(origin(editor.merge(terminal), screen), (-400, -50).into());
        assert_eq!(origin(terminal, screen), (0, -50).into());
    }
}

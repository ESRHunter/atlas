use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, GestureBeginEvent,
        GesturePinchUpdateEvent, InputBackend, InputEvent, KeyState, KeyboardKeyEvent, Keycode,
        PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    },
    input::{
        keyboard::FilterResult,
        pointer::{AxisFrame, ButtonEvent, MotionEvent},
    },
    utils::{Logical, Point, SERIAL_COUNTER},
};

use crate::Atlas;

type Position = Point<f64, Logical>;

// Space stores integer origins. Keep subpixel movement between events at high zoom.
fn pan_step(remainder: &mut Position, delta: Position) -> Point<i32, Logical> {
    let total = *remainder + delta;
    let step = (total + Position::from((0.5, 0.5))).to_i32_floor();
    *remainder = total - step.to_f64();
    step
}

// Linux KEY_LEFTMETA / KEY_RIGHTMETA with the XKB offset used by both backends.
fn is_win(key: Keycode) -> bool {
    matches!(key.raw(), 133 | 134)
}

impl Atlas {
    fn win_down(&self) -> bool {
        self.seat
            .get_keyboard()
            .unwrap()
            .pressed_keys()
            .into_iter()
            .any(is_win)
    }

    pub fn cancel_camera(&mut self) {
        self.places.pinch_start = None;
        // Winit filters synthetic key-up events when the host changes keyboard focus.
        self.places.pan_remainder = None;
        self.places.absolute_sample = None;
        let keyboard = self.seat.get_keyboard().unwrap();
        for key in keyboard.pressed_keys().into_iter().filter(|k| is_win(*k)) {
            self.keyboard_event(
                key,
                KeyState::Released,
                self.start_time.elapsed().as_millis() as u32,
            );
        }
    }

    pub fn relative_motion(&mut self, delta: Position, time: u32) {
        let current = self.seat.get_pointer().unwrap().current_location();
        if self.can_pan() {
            self.pointer_motion(current, Some(delta), time);
        } else {
            self.pointer_motion(self.clamp_pointer(current + delta), None, time);
        }
    }

    fn absolute_motion(&mut self, pos: Position, time: u32) {
        let current = self.seat.get_pointer().unwrap().current_location();
        if self.can_pan() {
            // Absolute devices report a position relative to the output, not the canvas.
            let origin = self
                .space
                .output_geometry(self.active_output())
                .unwrap()
                .loc
                .to_f64();
            let local = pos - origin;
            let previous = self
                .places
                .absolute_sample
                .replace(local)
                .unwrap_or(current - origin);
            self.pointer_motion(current, Some(local - previous), time);
        } else {
            self.places.absolute_sample = None;
            self.pointer_motion(pos, None, time);
        }
    }

    pub fn can_pan(&self) -> bool {
        let keyboard = self.seat.get_keyboard().unwrap();
        let mods = keyboard.modifier_state();
        mods.logo
            && self.win_down()
            && !mods.ctrl
            && !mods.alt
            && self.layout() == crate::tiling::Layout::Floating
            && !self.locked()
            && !keyboard.is_grabbed()
            && !self.seat.get_pointer().unwrap().is_grabbed()
            && self.fullscreen_on(self.active_output()).is_none()
            && (keyboard.current_focus().is_none() || self.focused_window().is_some())
    }

    fn hover_focus(&mut self, pos: Position) {
        use smithay::wayland::shell::wlr_layer::Layer;
        if !self.config.focus_follows_mouse
            || self.locked()
            || self.seat.get_pointer().unwrap().is_grabbed()
            || self.panel_x(pos).is_some()
            || self.layer_at(pos, [Layer::Overlay, Layer::Top]).is_some()
        {
            return;
        }
        let keyboard = self.seat.get_keyboard().unwrap();
        if keyboard.is_grabbed() {
            return;
        }
        let current = self.focused_window();
        // Keep keyboard focus in launchers and other layer-shell surfaces.
        if current.is_none() && keyboard.current_focus().is_some() {
            return;
        }
        let Some((w, _)) = self.space.element_under(pos) else {
            return;
        };
        if current.as_ref() != Some(w)
            && !w
                .x11_surface()
                .is_some_and(|x| x.is_override_redirect() || x.is_popup())
        {
            self.raise_and_focus(&w.clone());
        }
    }

    fn pointer_motion(&mut self, pos: Position, pan: Option<Position>, time: u32) {
        let pointer = self.seat.get_pointer().unwrap();
        let mut location = pos;
        if let Some(delta) = pan {
            let output = self.active_output().clone();
            let step = pan_step(
                self.places
                    .pan_remainder
                    .get_or_insert_with(Default::default),
                delta.upscale(self.config.camera_speed),
            );
            if step.x != 0 || step.y != 0 {
                let origin = self.space.output_geometry(&output).unwrap().loc + step;
                crate::outputs::position_outputs(
                    &mut self.space,
                    &output,
                    origin,
                    output.current_scale().fractional_scale(),
                );
                location += step.to_f64();
            }
        } else {
            self.hover_focus(pos);
        }
        let under = if pan.is_some() {
            None
        } else {
            self.surface_under(location)
        };
        pointer.motion(
            self,
            under,
            &MotionEvent {
                location,
                serial: SERIAL_COUNTER.next_serial(),
                time,
            },
        );
        pointer.frame(self);
    }

    pub fn raise_and_focus(&mut self, window: &smithay::desktop::Window) {
        if self.locked() || self.space.element_location(window).is_none() {
            return;
        }
        if let Some(x) = window.x11_surface() {
            if x.is_override_redirect() {
                return;
            }
            if let Some(wm) = &mut self.xwm {
                let _ = wm.raise_window(x);
            }
        }
        self.space.raise_element(window, true);
        let keyboard = self.seat.get_keyboard().unwrap();
        keyboard.set_focus(
            self,
            Some(crate::x11::Focus::window(window)),
            SERIAL_COUNTER.next_serial(),
        );
        for w in self.space.elements() {
            let Some(surface) = w.toplevel() else {
                continue;
            };
            if surface.is_initial_configure_sent() {
                surface.send_pending_configure();
            }
        }
    }

    pub fn xdrag(
        &mut self,
        x: &smithay::xwayland::X11Surface,
        edge: Option<crate::grabs::resize_grab::ResizeEdge>,
    ) {
        use smithay::input::pointer::Focus;
        let pointer = self.seat.get_pointer().unwrap();
        let Some(start_data) = pointer.grab_start_data() else {
            return;
        };
        let Some(window) = self.xwindow(x) else {
            return;
        };
        if start_data.focus.as_ref().map(|f| &f.0) != x.wl_surface().as_ref() {
            return;
        }
        if self.locked() || self.mode(&window).sized() {
            return;
        }
        let rect = self.space.element_geometry(&window).unwrap();
        let serial = SERIAL_COUNTER.next_serial();
        if let Some(edge) = edge {
            if self.tiled(&window) {
                return;
            }
            pointer.set_grab(
                self,
                crate::grabs::ResizeSurfaceGrab::start(start_data, window, edge, rect),
                serial,
                Focus::Clear,
            );
        } else {
            pointer.set_grab(
                self,
                crate::grabs::MoveSurfaceGrab {
                    start_data,
                    window,
                    initial_window_location: rect.loc,
                },
                serial,
                Focus::Clear,
            );
        }
    }

    fn start_drag(
        &mut self,
        window: smithay::desktop::Window,
        button: u32,
        serial: smithay::utils::Serial,
        resize: bool,
    ) {
        use crate::grabs::{resize_grab::ResizeEdge, MoveSurfaceGrab, ResizeSurfaceGrab};
        use smithay::input::pointer::{Focus, GrabStartData};
        use smithay::wayland::seat::WaylandFocus;
        if self.locked() || self.mode(&window).sized() {
            return;
        }
        let Some(rect) = self.space.element_geometry(&window) else {
            return;
        };
        let pointer = self.seat.get_pointer().unwrap();
        let location = pointer.current_location();
        let edge = if !resize {
            None
        } else if !self.tiled(&window) {
            let x = if location.x < (rect.loc.x + rect.size.w / 2) as f64 {
                ResizeEdge::LEFT
            } else {
                ResizeEdge::RIGHT
            };
            let y = if location.y < (rect.loc.y + rect.size.h / 2) as f64 {
                ResizeEdge::TOP
            } else {
                ResizeEdge::BOTTOM
            };
            Some(x | y)
        } else {
            return;
        };
        let start_data = GrabStartData {
            location,
            button,
            focus: window
                .wl_surface()
                .map(|s| (s.into_owned(), rect.loc.to_f64())),
        };
        match edge {
            None => pointer.set_grab(
                self,
                MoveSurfaceGrab {
                    start_data,
                    window,
                    initial_window_location: rect.loc,
                },
                serial,
                Focus::Clear,
            ),
            Some(edges) => pointer.set_grab(
                self,
                ResizeSurfaceGrab::start(start_data, window, edges, rect).with_diagonal_drag(),
                serial,
                Focus::Clear,
            ),
        }
    }

    fn keyboard_event(&mut self, key: Keycode, key_state: KeyState, time: u32) {
        // Ignore repeated downs and late releases after a focus reset.
        if is_win(key)
            && self
                .seat
                .get_keyboard()
                .unwrap()
                .pressed_keys()
                .contains(&key)
                == (key_state == KeyState::Pressed)
        {
            return;
        }
        let serial = SERIAL_COUNTER.next_serial();
        let action = self.seat.get_keyboard().unwrap().input(
            self,
            key,
            key_state,
            serial,
            time,
            |state, mods, symbol| {
                if state.locked() {
                    return FilterResult::Forward;
                }
                if key_state == smithay::backend::input::KeyState::Released {
                    if state.places.intercepted.remove(&key) {
                        return FilterResult::Intercept(None);
                    }
                } else if state.session.is_some()
                    && mods.ctrl
                    && mods.alt
                    && (67..=76).contains(&key.raw())
                {
                    use smithay::backend::session::Session;
                    if let Some(session) = state.session.as_mut() {
                        if let Err(err) = session.change_vt(key.raw() as i32 - 66) {
                            eprintln!("{err}");
                        }
                    }
                    state.places.intercepted.insert(key);
                    return FilterResult::Intercept(None);
                } else if let Some(action) = symbol
                    .raw_latin_sym_or_raw_current_sym()
                    .and_then(|sym| state.config.shortcut(mods, sym.raw()))
                {
                    if matches!(action, crate::places::Action::Column(_))
                        && state.layout() == crate::tiling::Layout::Floating
                    {
                        return FilterResult::Forward;
                    }
                    state.places.intercepted.insert(key);
                    return FilterResult::Intercept(Some(action));
                }
                FilterResult::Forward
            },
        );
        if self.places.pan_remainder.is_some()
            && is_win(key)
            && key_state == KeyState::Released
            && !self.win_down()
        {
            self.places.pan_remainder = None;
            self.places.absolute_sample = None;
            self.hover_focus(self.seat.get_pointer().unwrap().current_location());
            self.refresh_pointer();
        }
        if let Some(Some(action)) = action {
            self.navigate(action, time);
        }
    }

    pub fn process_input_event<I: InputBackend>(&mut self, event: InputEvent<I>) {
        match event {
            InputEvent::Keyboard { event, .. } => {
                let time = Event::time_msec(&event);

                let key = event.key_code();
                self.keyboard_event(key, event.state(), time);
            }
            InputEvent::PointerMotion { event } => {
                let factor = self.active_output().current_scale().fractional_scale();
                self.relative_motion(event.delta().downscale(factor), event.time_msec());
            }
            InputEvent::PointerMotionAbsolute { event, .. } => {
                let output_geo = self
                    .space
                    .outputs()
                    .filter_map(|o| self.space.output_geometry(o))
                    .reduce(smithay::utils::Rectangle::merge)
                    .unwrap();

                let pos = self.clamp_pointer(
                    event.position_transformed(output_geo.size) + output_geo.loc.to_f64(),
                );

                self.absolute_motion(pos, event.time_msec());
            }
            InputEvent::PointerButton { event, .. } => {
                let pointer = self.seat.get_pointer().unwrap();
                let keyboard = self.seat.get_keyboard().unwrap();

                let serial = SERIAL_COUNTER.next_serial();

                let button = event.button_code();

                let button_state = event.state();
                if self.locked() {
                    if button_state == ButtonState::Pressed {
                        if let Some((s, _)) = self.surface_under(pointer.current_location()) {
                            keyboard.set_focus(self, Some(crate::x11::Focus::Wayland(s)), serial);
                        }
                    }
                    pointer.button(
                        self,
                        &ButtonEvent {
                            button,
                            state: button_state,
                            serial,
                            time: event.time_msec(),
                        },
                    );
                    pointer.frame(self);
                    return;
                }
                if button_state == ButtonState::Released && self.panel.pressed == Some(button) {
                    self.panel.pressed = None;
                    return;
                }
                if button_state == ButtonState::Pressed && !pointer.is_grabbed() {
                    if let Some(x) = self.panel_x(pointer.current_location()) {
                        self.panel.pressed = Some(button);
                        self.panel_click(x, button, event.time_msec());
                        return;
                    }
                }

                if ButtonState::Pressed == button_state && !pointer.is_grabbed() {
                    // A popup or window can move under a stationary pointer.
                    self.refresh_pointer();
                    use smithay::wayland::shell::wlr_layer::Layer;
                    if let Some((surface, _)) =
                        self.layer_at(pointer.current_location(), [Layer::Overlay, Layer::Top])
                    {
                        let root = smithay::desktop::layer_map_for_output(self.active_output())
                            .layer_for_surface(&surface, smithay::desktop::WindowSurfaceType::ALL)
                            .filter(|layer| layer.can_receive_keyboard_focus())
                            .map(|layer| layer.wl_surface().clone());
                        if let Some(root) = root {
                            keyboard.set_focus(
                                self,
                                Some(crate::x11::Focus::Wayland(root)),
                                serial,
                            );
                        }
                    } else if let Some((window, _loc)) = self
                        .space
                        .element_under(pointer.current_location())
                        .map(|(w, l)| (w.clone(), l))
                    {
                        self.raise_and_focus(&window);
                        let mods = keyboard.modifier_state();
                        let resize = self.config.resize_shortcut(&mods, button);
                        if resize
                            || (button == self.config.move_button
                                && self.config.mouse_modifier(&mods))
                        {
                            self.start_drag(window, button, serial, resize);
                        }
                    } else {
                        self.space.elements().for_each(|window| {
                            window.set_activated(false);
                            let Some(surface) = window.toplevel() else {
                                return;
                            };
                            if surface.is_initial_configure_sent() {
                                surface.send_pending_configure();
                            }
                        });
                        keyboard.set_focus(self, None, serial);
                    }
                }

                pointer.button(
                    self,
                    &ButtonEvent {
                        button,
                        state: button_state,
                        serial,
                        time: event.time_msec(),
                    },
                );
                pointer.frame(self);
            }
            InputEvent::GesturePinchBegin { event } => {
                self.places.pinch_start = (event.fingers() == 2
                    && !self.locked()
                    && self.layout() == crate::tiling::Layout::Floating
                    && !self.seat.get_keyboard().unwrap().is_grabbed()
                    && !self.seat.get_pointer().unwrap().is_grabbed()
                    && self.fullscreen_on(self.active_output()).is_none())
                .then(|| self.active_output().current_scale().fractional_scale());
            }
            InputEvent::GesturePinchUpdate { event } => {
                if let Some(start) = self.places.pinch_start {
                    self.navigate(
                        crate::places::Action::ZoomTo(start * event.scale()),
                        event.time_msec(),
                    );
                }
            }
            InputEvent::GesturePinchEnd { .. } => self.places.pinch_start = None,
            InputEvent::PointerAxis { event, .. } => {
                let source = event.source();

                let horizontal_amount = event.amount(Axis::Horizontal).unwrap_or_else(|| {
                    event.amount_v120(Axis::Horizontal).unwrap_or(0.0) * 15.0 / 120.
                });
                let vertical_amount = event.amount(Axis::Vertical).unwrap_or_else(|| {
                    event.amount_v120(Axis::Vertical).unwrap_or(0.0) * 15.0 / 120.
                });
                let horizontal_amount_discrete = event.amount_v120(Axis::Horizontal);
                let vertical_amount_discrete = event.amount_v120(Axis::Vertical);

                if self.can_pan() {
                    let mut delta = Point::from((horizontal_amount, vertical_amount));
                    if self.seat.get_keyboard().unwrap().modifier_state().shift
                        && horizontal_amount == 0.
                    {
                        delta = (vertical_amount, 0.).into();
                    }
                    let speed = if source == AxisSource::Wheel { 4. } else { 1. };
                    let scale = self.active_output().current_scale().fractional_scale();
                    let pos = self.seat.get_pointer().unwrap().current_location();
                    self.pointer_motion(pos, Some(delta.upscale(speed / scale)), event.time_msec());
                    return;
                }
                let keyboard = self.seat.get_keyboard().unwrap();
                let mods = keyboard.modifier_state();
                let modified = self.config.mouse_modifier(&mods);
                if self.layout() == crate::tiling::Layout::Tile && !self.locked() {
                    let pointer = self.seat.get_pointer().unwrap();
                    let pos = pointer.current_location();
                    let plain = !mods.alt && !mods.ctrl && !mods.shift && !mods.logo;
                    let delta = if vertical_amount != 0. {
                        vertical_amount
                    } else {
                        horizontal_amount
                    };
                    if delta != 0.
                        && !pointer.is_grabbed()
                        && !keyboard.is_grabbed()
                        && (modified || (plain && self.surface_under(pos).is_none()))
                    {
                        // Accumulate high-resolution wheel events and touchpad motion.
                        let ticks = if vertical_amount != 0. {
                            vertical_amount_discrete
                        } else {
                            horizontal_amount_discrete
                        };
                        let step = ticks.map(|v| v / 120.).unwrap_or_else(|| {
                            if source == AxisSource::Wheel {
                                delta.signum()
                            } else {
                                delta / 60.
                            }
                        });
                        let scroll = &mut self.places.column_scroll;
                        if *scroll * step < 0. {
                            *scroll = 0.;
                        }
                        *scroll += step;
                        if scroll.abs() < 1. {
                            return;
                        }
                        let direction = if *scroll < 0. { -1 } else { 1 };
                        *scroll = scroll.fract();
                        if modified {
                            self.navigate(
                                crate::places::Action::Column(direction),
                                event.time_msec(),
                            );
                        } else {
                            self.scroll_columns(direction);
                        }
                        return;
                    }
                } else if modified && !self.locked() && !keyboard.is_grabbed() {
                    let steps = vertical_amount_discrete
                        .map(|v| -v / 120.)
                        .unwrap_or_else(|| {
                            if source == AxisSource::Wheel {
                                -vertical_amount.signum()
                            } else {
                                -vertical_amount / 50.
                            }
                        });
                    if vertical_amount != 0. {
                        let scale = self.active_output().current_scale().fractional_scale();
                        self.navigate(
                            crate::places::Action::ZoomTo(
                                scale * self.config.zoom_step.powf(steps),
                            ),
                            event.time_msec(),
                        );
                    }
                    return;
                }
                self.places.column_scroll = 0.;
                let mut frame = AxisFrame::new(event.time_msec()).source(source);
                if horizontal_amount != 0.0 {
                    frame = frame.value(Axis::Horizontal, horizontal_amount);
                    if let Some(discrete) = horizontal_amount_discrete {
                        frame = frame.v120(Axis::Horizontal, discrete as i32);
                    }
                }
                if vertical_amount != 0.0 {
                    frame = frame.value(Axis::Vertical, vertical_amount);
                    if let Some(discrete) = vertical_amount_discrete {
                        frame = frame.v120(Axis::Vertical, discrete as i32);
                    }
                }

                if source == AxisSource::Finger {
                    if event.amount(Axis::Horizontal) == Some(0.0) {
                        frame = frame.stop(Axis::Horizontal);
                    }
                    if event.amount(Axis::Vertical) == Some(0.0) {
                        frame = frame.stop(Axis::Vertical);
                    }
                }

                let pointer = self.seat.get_pointer().unwrap();
                pointer.axis(self, frame);
                pointer.frame(self);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn pan_keeps_subpixel_motion_in_both_directions() {
        let mut remainder = Position::default();
        let mut origin = Point::<i32, Logical>::default();
        for _ in 0..100 {
            origin += pan_step(&mut remainder, (-0.25, 0.125).into());
        }
        assert_eq!(origin, (-25, 13).into());
        for _ in 0..100 {
            origin += pan_step(&mut remainder, (0.25, -0.125).into());
        }
        assert_eq!(origin, (0, 0).into());
    }
    #[test]
    #[ignore = "requires Foot, the stock ATLAS_CONFIG and a private XDG_RUNTIME_DIR"]
    fn headless_pan_and_hover() {
        use smithay::{
            backend::input::KeyState,
            output::{Mode, Output, PhysicalProperties, Subpixel},
            reexports::{calloop::EventLoop, wayland_server::Display},
        };
        use std::time::{Duration, Instant};
        let mut events = EventLoop::try_new().unwrap();
        let mut state = Atlas::new(
            &mut events,
            Display::new().unwrap(),
            crate::config::Config::load().unwrap(),
        )
        .unwrap();
        let out = Output::new(
            "test".into(),
            PhysicalProperties {
                size: (0, 0).into(),
                subpixel: Subpixel::Unknown,
                make: String::new(),
                model: String::new(),
            },
        );
        let mode = Mode {
            size: (1440, 900).into(),
            refresh: 60000,
        };
        out.change_current_state(Some(mode), None, None, Some((0, 0).into()));
        out.set_preferred(mode);
        let _global = out.create_global::<Atlas>(&state.display_handle);
        state.space.map_output(&out, (0, 0));
        state.config.desktop_mode = crate::tiling::Layout::Floating;
        state.config.camera_speed = 1.;
        for n in 1..=2 {
            let mut args = state.config.commands["terminal"].clone();
            args.extend(["sleep", "8"].map(String::from));
            let command = state.command(&args).unwrap();
            assert!(command.get_args().any(|a| a
                == format!("--font=monospace:size={}", state.config.terminal_font_size).as_str()));
            state.spawn(&args).unwrap();
            let start = Instant::now();
            while state
                .space
                .elements()
                .filter(|w| !w.geometry().is_empty())
                .count()
                < n
            {
                assert!(start.elapsed() < Duration::from_secs(4));
                events
                    .dispatch(Duration::from_millis(10), &mut state)
                    .unwrap();
                state.display_handle.flush_clients().unwrap();
                state.prepare_frame();
                state.finish_frame(&out);
            }
        }
        let windows = state.places.groups[0].clone();
        assert_eq!(
            state.geometry(&windows[0]).unwrap().size,
            (state.config.window_width, state.config.window_height).into()
        );
        state.move_window(windows[1].clone(), (740, 100).into());
        state.pointer_motion((200., 150.).into(), None, 1);
        assert_eq!(state.focused_window().as_ref(), Some(&windows[0]));
        state.config.focus_follows_mouse = false;
        state.pointer_motion((1000., 150.).into(), None, 2);
        assert_eq!(state.focused_window().as_ref(), Some(&windows[0]));
        state.config.focus_follows_mouse = true;
        state.pointer_motion((1010., 150.).into(), None, 3);
        assert_eq!(state.focused_window().as_ref(), Some(&windows[1]));
        let super_key =
            |state: &mut Atlas, key_state| state.keyboard_event(133u32.into(), key_state, 4);
        state.change(&windows[1], crate::windows::Change::Maximize(true), None);
        let saved = windows
            .iter()
            .map(|w| state.geometry(w))
            .collect::<Vec<_>>();
        super_key(&mut state, KeyState::Pressed);
        assert!(state.can_pan());
        let pointer = state.seat.get_pointer().unwrap();
        state.config.camera_speed = 2.;
        state.relative_motion((50., -30.).into(), 5);
        assert_eq!(
            state.space.output_geometry(&out).unwrap().loc,
            (100, -60).into()
        );
        state.config.camera_speed = 0.5;
        state.relative_motion((-200., 120.).into(), 5);
        assert_eq!(
            state.space.output_geometry(&out).unwrap().loc,
            (0, 0).into()
        );
        state.config.camera_speed = 1.;
        for (x, y) in [(-3000., -2200.), (6000., 4400.), (-3000., -2200.)] {
            let before = state.space.output_geometry(&out).unwrap().loc;
            state.relative_motion((x, y).into(), 5);
            state.prepare_frame();
            assert_eq!(
                state.space.output_geometry(&out).unwrap().loc,
                before + Point::from((x as i32, y as i32))
            );
            for (w, rect) in windows.iter().zip(&saved) {
                assert_eq!(state.geometry(w), *rect);
            }
            let origin = state.space.output_geometry(&out).unwrap().loc;
            assert_eq!(
                pointer.current_location() - origin.to_f64(),
                (1010., 150.).into()
            );
            assert_eq!(state.focused_window().as_ref(), Some(&windows[1]));
        }
        assert_eq!(
            state.space.output_geometry(&out).unwrap().loc,
            (0, 0).into()
        );
        super_key(&mut state, KeyState::Released);
        assert!(!state.can_pan());
        assert!(state.places.pan_remainder.is_none());
        state.relative_motion((10., 20.).into(), 6);
        assert_eq!(
            state.space.output_geometry(&out).unwrap().loc,
            (0, 0).into()
        );
        super_key(&mut state, KeyState::Pressed);
        state.absolute_motion((1050., 180.).into(), 7);
        let stopped = state.space.output_geometry(&out).unwrap().loc;
        assert_eq!(stopped, (30, 10).into());
        assert_eq!(
            pointer.current_location() - stopped.to_f64(),
            (1020., 170.).into()
        );
        state.absolute_motion((1080., 190.).into(), 7);
        assert_eq!(state.space.output_geometry(&out).unwrap().loc, stopped);
        state.cancel_camera();
        super_key(&mut state, KeyState::Released);
        assert!(!state.can_pan());
        state.absolute_motion((900., 300.).into(), 8);
        state.prepare_frame();
        assert_eq!(state.space.output_geometry(&out).unwrap().loc, stopped);
        for (w, rect) in windows.iter().zip(&saved) {
            assert_eq!(state.geometry(w), *rect);
        }
        let keyboard = state.seat.get_keyboard().unwrap();
        let layout = || keyboard.modifier_state().serialized.layout_effective;
        let before = layout();
        state.keyboard_event(66u32.into(), KeyState::Pressed, 9);
        state.keyboard_event(66u32.into(), KeyState::Released, 10);
        assert_eq!(layout(), before);
        super_key(&mut state, KeyState::Pressed);
        state.keyboard_event(65u32.into(), KeyState::Pressed, 11);
        state.keyboard_event(65u32.into(), KeyState::Released, 12);
        super_key(&mut state, KeyState::Released);
        assert_ne!(layout(), before);

        let anchor = pointer.current_location();
        let hit = state.surface_under(anchor).unwrap().0;
        state.navigate(crate::places::Action::ZoomTo(1.75), 13);
        assert_eq!(out.current_scale().fractional_scale(), 1.75);
        let after = pointer.current_location();
        assert!((after.x - anchor.x).abs() <= 0.51 && (after.y - anchor.y).abs() <= 0.51);
        assert_eq!(pointer.current_focus(), Some(hit));
        state.prepare_frame();
        state.navigate(crate::places::Action::ZoomTo(1.), 14);
        state.prepare_frame();
        for child in &mut state.children {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

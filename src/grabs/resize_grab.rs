use crate::Atlas;
use smithay::{
    desktop::{Space, Window},
    input::pointer::{
        AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
        GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
        GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData as PointerGrabStartData,
        MotionEvent, PointerGrab, PointerInnerHandle, RelativeMotionEvent,
    },
    reexports::{
        wayland_protocols::xdg::shell::server::xdg_toplevel,
        wayland_server::protocol::wl_surface::WlSurface,
    },
    utils::{Logical, Point, Rectangle, Size},
    wayland::{compositor, shell::xdg::SurfaceCachedState},
};
use std::cell::RefCell;

bitflags::bitflags! {
    #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
    pub struct ResizeEdge: u32 {
        const TOP          = 0b0001;
        const BOTTOM       = 0b0010;
        const LEFT         = 0b0100;
        const RIGHT        = 0b1000;

        const TOP_LEFT     = Self::TOP.bits() | Self::LEFT.bits();
        const BOTTOM_LEFT  = Self::BOTTOM.bits() | Self::LEFT.bits();

        const TOP_RIGHT    = Self::TOP.bits() | Self::RIGHT.bits();
        const BOTTOM_RIGHT = Self::BOTTOM.bits() | Self::RIGHT.bits();
    }
}

impl From<xdg_toplevel::ResizeEdge> for ResizeEdge {
    #[inline]
    fn from(x: xdg_toplevel::ResizeEdge) -> Self {
        Self::from_bits(x as u32).unwrap()
    }
}

pub struct ResizeSurfaceGrab {
    start_data: PointerGrabStartData<Atlas>,
    window: Window,
    diagonal: Option<ResizeEdge>,
    edges: ResizeEdge,

    initial_rect: Rectangle<i32, Logical>,
    last_window_size: Size<i32, Logical>,
}

fn diagonal_motion(delta: Point<f64, Logical>) -> bool {
    let (a, b) = (delta.x.abs(), delta.y.abs());
    a.min(b) >= 8. && a.min(b) >= 0.4 * a.max(b)
}

impl ResizeSurfaceGrab {
    // Atlas-owned edges can turn into a corner drag. Keep explicit client requests axis-locked.
    pub fn with_diagonal_drag(mut self) -> Self {
        if self.edges.bits().count_ones() == 1 {
            let p = self.start_data.location - self.initial_rect.loc.to_f64();
            let size = self.initial_rect.size;
            let horizontal = if p.x < size.w as f64 / 2. {
                ResizeEdge::LEFT
            } else {
                ResizeEdge::RIGHT
            };
            let vertical = if p.y < size.h as f64 / 2. {
                ResizeEdge::TOP
            } else {
                ResizeEdge::BOTTOM
            };
            self.diagonal = Some(horizontal | vertical);
        }
        self
    }

    pub fn start(
        start_data: PointerGrabStartData<Atlas>,
        window: Window,
        edges: ResizeEdge,
        initial_window_rect: Rectangle<i32, Logical>,
    ) -> Self {
        let initial_rect = initial_window_rect;

        if let Some(top) = window.toplevel() {
            ResizeSurfaceState::with(top.wl_surface(), |state| {
                *state = ResizeSurfaceState::Resizing {
                    edges,
                    initial_rect,
                };
            });
        }

        Self {
            start_data,
            window,
            edges,
            initial_rect,
            last_window_size: initial_rect.size,
            diagonal: None,
        }
    }
}

impl PointerGrab<Atlas> for ResizeSurfaceGrab {
    fn motion(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        // While the grab is active, no client has pointer focus
        handle.motion(data, None, event);

        let mut delta = event.location - self.start_data.location;

        if self.diagonal.is_some() && diagonal_motion(delta) {
            self.edges = self.diagonal.take().unwrap();
            if let Some(top) = self.window.toplevel() {
                ResizeSurfaceState::with(top.wl_surface(), |state| {
                    *state = ResizeSurfaceState::Resizing {
                        edges: self.edges,
                        initial_rect: self.initial_rect,
                    };
                });
            }
        }

        let mut new_window_width = self.initial_rect.size.w;
        let mut new_window_height = self.initial_rect.size.h;

        if self.edges.intersects(ResizeEdge::LEFT | ResizeEdge::RIGHT) {
            if self.edges.intersects(ResizeEdge::LEFT) {
                delta.x = -delta.x;
            }

            new_window_width = (self.initial_rect.size.w as f64 + delta.x) as i32;
        }

        if self.edges.intersects(ResizeEdge::TOP | ResizeEdge::BOTTOM) {
            if self.edges.intersects(ResizeEdge::TOP) {
                delta.y = -delta.y;
            }

            new_window_height = (self.initial_rect.size.h as f64 + delta.y) as i32;
        }

        if let Some(x) = self.window.x11_surface() {
            let mut rect = self.initial_rect;
            rect.size.w = new_window_width.clamp(1, 65535);
            rect.size.h = new_window_height.clamp(1, 65535);
            if self.edges.contains(ResizeEdge::LEFT) {
                rect.loc.x += self.initial_rect.size.w - rect.size.w;
            }
            if self.edges.contains(ResizeEdge::TOP) {
                rect.loc.y += self.initial_rect.size.h - rect.size.h;
            }
            if x.configure(rect).is_ok() {
                data.space.map_element(self.window.clone(), rect.loc, false);
            }
            return;
        }
        let (min_size, max_size) =
            compositor::with_states(self.window.toplevel().unwrap().wl_surface(), |states| {
                let mut guard = states.cached_state.get::<SurfaceCachedState>();
                let data = guard.current();
                (data.min_size, data.max_size)
            });

        let min_width = min_size.w.max(1);
        let min_height = min_size.h.max(1);

        let max_width = if max_size.w == 0 {
            i32::MAX
        } else {
            max_size.w
        };
        let max_height = if max_size.h == 0 {
            i32::MAX
        } else {
            max_size.h
        };

        self.last_window_size = Size::from((
            new_window_width.max(min_width).min(max_width),
            new_window_height.max(min_height).min(max_height),
        ));

        let xdg = self.window.toplevel().unwrap();
        xdg.with_pending_state(|state| {
            state.states.set(xdg_toplevel::State::Resizing);
            state.size = Some(self.last_window_size);
        });

        xdg.send_pending_configure();
    }

    fn relative_motion(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &RelativeMotionEvent,
    ) {
        handle.relative_motion(data, focus, event);
    }

    fn button(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        event: &ButtonEvent,
    ) {
        handle.button(data, event);

        if !handle.current_pressed().contains(&self.start_data.button) {
            // No more buttons are pressed, release the grab.
            handle.unset_grab(self, data, event.serial, event.time, true);

            let Some(xdg) = self.window.toplevel() else {
                return;
            };
            xdg.with_pending_state(|state| {
                state.states.unset(xdg_toplevel::State::Resizing);
                state.size = Some(self.last_window_size);
            });

            let serial = xdg.send_configure();

            ResizeSurfaceState::with(xdg.wl_surface(), |state| {
                *state = ResizeSurfaceState::WaitingForLastCommit {
                    serial,
                    edges: self.edges,
                    initial_rect: self.initial_rect,
                };
            });
        }
    }

    fn axis(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        details: AxisFrame,
    ) {
        handle.axis(data, details)
    }

    fn frame(&mut self, data: &mut Atlas, handle: &mut PointerInnerHandle<'_, Atlas>) {
        handle.frame(data);
    }

    fn gesture_swipe_begin(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        event: &GestureSwipeBeginEvent,
    ) {
        handle.gesture_swipe_begin(data, event)
    }

    fn gesture_swipe_update(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        event: &GestureSwipeUpdateEvent,
    ) {
        handle.gesture_swipe_update(data, event)
    }

    fn gesture_swipe_end(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        event: &GestureSwipeEndEvent,
    ) {
        handle.gesture_swipe_end(data, event)
    }

    fn gesture_pinch_begin(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        event: &GesturePinchBeginEvent,
    ) {
        handle.gesture_pinch_begin(data, event)
    }

    fn gesture_pinch_update(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        event: &GesturePinchUpdateEvent,
    ) {
        handle.gesture_pinch_update(data, event)
    }

    fn gesture_pinch_end(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        event: &GesturePinchEndEvent,
    ) {
        handle.gesture_pinch_end(data, event)
    }

    fn gesture_hold_begin(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        event: &GestureHoldBeginEvent,
    ) {
        handle.gesture_hold_begin(data, event)
    }

    fn gesture_hold_end(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        event: &GestureHoldEndEvent,
    ) {
        handle.gesture_hold_end(data, event)
    }

    fn start_data(&self) -> &PointerGrabStartData<Atlas> {
        &self.start_data
    }

    fn unset(&mut self, _data: &mut Atlas) {}
}

/// State of the resize operation.
///
/// It is stored inside of WlSurface,
/// and can be accessed using [`ResizeSurfaceState::with`]
#[derive(Debug, Clone, Copy, Eq, PartialEq, Default)]
enum ResizeSurfaceState {
    #[default]
    Idle,
    Resizing {
        edges: ResizeEdge,
        /// The initial window size and location.
        initial_rect: Rectangle<i32, Logical>,
    },
    /// Resize is done, we are now waiting for last commit, to do the final move
    WaitingForLastCommit {
        serial: smithay::utils::Serial,
        edges: ResizeEdge,
        /// The initial window size and location.
        initial_rect: Rectangle<i32, Logical>,
    },
}

impl ResizeSurfaceState {
    fn with<F, T>(surface: &WlSurface, cb: F) -> T
    where
        F: FnOnce(&mut Self) -> T,
    {
        compositor::with_states(surface, |states| {
            states.data_map.insert_if_missing(RefCell::<Self>::default);
            let state = states.data_map.get::<RefCell<Self>>().unwrap();

            cb(&mut state.borrow_mut())
        })
    }

    fn commit(
        &mut self,
        ack: Option<smithay::utils::Serial>,
    ) -> Option<(ResizeEdge, Rectangle<i32, Logical>)> {
        match *self {
            Self::Resizing {
                edges,
                initial_rect,
            } => Some((edges, initial_rect)),
            Self::WaitingForLastCommit {
                serial,
                edges,
                initial_rect,
            } => {
                // Earlier buffers may arrive after button release. Keep the opposite
                // corner fixed until the client commits the final configure.
                if ack.is_some_and(|ack| ack >= serial) {
                    *self = Self::Idle;
                }

                Some((edges, initial_rect))
            }
            Self::Idle => None,
        }
    }
}

/// Should be called on `WlSurface::commit`
pub fn handle_commit(space: &mut Space<Window>, surface: &WlSurface) -> Option<()> {
    let window = space
        .elements()
        .find(|w| w.toplevel().is_some_and(|t| t.wl_surface() == surface))
        .cloned()?;

    let mut window_loc = space.element_location(&window)?;
    let geometry = window.geometry();

    let ack = compositor::with_states(surface, |states| {
        states
            .data_map
            .get::<smithay::wayland::shell::xdg::XdgToplevelSurfaceData>()
            .and_then(|attrs| attrs.lock().unwrap().current_serial)
    });
    let new_loc: Point<Option<i32>, Logical> = ResizeSurfaceState::with(surface, |state| {
        state
            .commit(ack)
            .and_then(|(edges, initial_rect)| {
                // If the window is being resized by top or left, its location must be adjusted
                // accordingly.
                edges.intersects(ResizeEdge::TOP_LEFT).then(|| {
                    let new_x = edges
                        .intersects(ResizeEdge::LEFT)
                        .then_some(initial_rect.loc.x + (initial_rect.size.w - geometry.size.w));

                    let new_y = edges
                        .intersects(ResizeEdge::TOP)
                        .then_some(initial_rect.loc.y + (initial_rect.size.h - geometry.size.h));

                    (new_x, new_y).into()
                })
            })
            .unwrap_or_default()
    });

    if let Some(new_x) = new_loc.x {
        window_loc.x = new_x;
    }
    if let Some(new_y) = new_loc.y {
        window_loc.y = new_y;
    }

    if new_loc.x.is_some() || new_loc.y.is_some() {
        // If TOP or LEFT side of the window got resized, we have to move it
        space.map_element(window, window_loc, false);
    }

    Some(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn diagonal_ignores_small_drift() {
        assert!(!diagonal_motion((90., 5.).into()));
        assert!(!diagonal_motion((9., 120.).into()));
        assert!(diagonal_motion((-45., 38.).into()));
        assert!(diagonal_motion((30., -30.).into()));
    }
    #[test]
    fn release_waits_for_the_last_resize_buffer() {
        let mut state = ResizeSurfaceState::WaitingForLastCommit {
            serial: 22u32.into(),
            edges: ResizeEdge::TOP_LEFT,
            initial_rect: Rectangle::new((42, 68).into(), (500, 280).into()),
        };
        assert!(state.commit(Some(21u32.into())).is_some());
        assert!(state.commit(Some(22u32.into())).is_some());
        assert!(state.commit(Some(22u32.into())).is_none());
    }
}

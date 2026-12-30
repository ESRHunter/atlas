use crate::Atlas;
use smithay::{
    desktop::Window,
    input::pointer::{
        AxisFrame, ButtonEvent, GestureHoldBeginEvent, GestureHoldEndEvent, GesturePinchBeginEvent,
        GesturePinchEndEvent, GesturePinchUpdateEvent, GestureSwipeBeginEvent,
        GestureSwipeEndEvent, GestureSwipeUpdateEvent, GrabStartData as PointerGrabStartData,
        MotionEvent, PointerGrab, PointerInnerHandle, RelativeMotionEvent,
    },
    reexports::wayland_server::protocol::wl_surface::WlSurface,
    utils::{Logical, Point},
};

pub struct MoveSurfaceGrab {
    pub start_data: PointerGrabStartData<Atlas>,
    pub window: Window,
    pub initial_window_location: Point<i32, Logical>,
}

impl PointerGrab<Atlas> for MoveSurfaceGrab {
    fn motion(
        &mut self,
        data: &mut Atlas,
        handle: &mut PointerInnerHandle<'_, Atlas>,
        _focus: Option<(WlSurface, Point<f64, Logical>)>,
        event: &MotionEvent,
    ) {
        // While the grab is active, no client has pointer focus
        handle.motion(data, None, event);

        if data.tiled(&self.window) {
            return;
        }
        let delta = event.location - self.start_data.location;
        let raw = self.initial_window_location.to_f64() + delta;
        let new_location = data.snap_location(&self.window, event.location, raw.to_i32_round());
        data.move_window(self.window.clone(), new_location);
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
            if data.tiled(&self.window) {
                data.swap_tile(&self.window, None, Some(handle.current_location()));
            }
            // No more buttons are pressed, release the grab.
            handle.unset_grab(self, data, event.serial, event.time, true);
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

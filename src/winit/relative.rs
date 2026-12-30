// Smithay forwards absolute Winit cursor events only. Receive relative motion
// on a second event queue belonging to the same Wayland display.
use smithay::backend::{renderer::gles::GlesRenderer, winit::WinitGraphicsBackend};
use smithay::reexports::winit::raw_window_handle::{HasDisplayHandle, RawDisplayHandle};
use wayland_client::{
    backend::Backend,
    delegate_noop,
    globals::{registry_queue_init, GlobalListContents},
    protocol::{
        wl_pointer::WlPointer,
        wl_registry,
        wl_seat::{self, WlSeat},
    },
    Connection, Dispatch, EventQueue, QueueHandle, WEnum,
};
use wayland_protocols::wp::relative_pointer::zv1::client::{
    zwp_relative_pointer_manager_v1::ZwpRelativePointerManagerV1 as Manager,
    zwp_relative_pointer_v1::{self as relative, ZwpRelativePointerV1 as Pointer},
};

struct Motion {
    manager: Manager,
    pointer: Option<(WlPointer, Pointer)>,
    delta: (f64, f64),
}
delegate_noop!(Motion: Manager);
delegate_noop!(Motion: ignore WlPointer);

impl Dispatch<wl_registry::WlRegistry, GlobalListContents> for Motion {
    fn event(
        _: &mut Self,
        _: &wl_registry::WlRegistry,
        _: wl_registry::Event,
        _: &GlobalListContents,
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
    }
}
impl Dispatch<WlSeat, ()> for Motion {
    fn event(
        state: &mut Self,
        seat: &WlSeat,
        event: wl_seat::Event,
        _: &(),
        _: &Connection,
        q: &QueueHandle<Self>,
    ) {
        if let wl_seat::Event::Capabilities {
            capabilities: WEnum::Value(caps),
        } = event
        {
            if caps.contains(wl_seat::Capability::Pointer) {
                state.pointer.get_or_insert_with(|| {
                    let p = seat.get_pointer(q, ());
                    let rel = state.manager.get_relative_pointer(&p, q, ());
                    (p, rel)
                });
            } else if let Some((p, rel)) = state.pointer.take() {
                rel.destroy();
                p.release();
            }
        }
    }
}
impl Dispatch<Pointer, ()> for Motion {
    fn event(
        state: &mut Self,
        _: &Pointer,
        event: relative::Event,
        _: &(),
        _: &Connection,
        _: &QueueHandle<Self>,
    ) {
        if let relative::Event::RelativeMotion { dx, dy, .. } = event {
            state.delta.0 += dx;
            state.delta.1 += dy;
        }
    }
}

type Graphics = WinitGraphicsBackend<GlesRenderer>;
pub(super) struct Preview {
    // Drop the borrowed Wayland connection before its owner.
    input: Option<(EventQueue<Motion>, Motion)>,
    graphics: Graphics,
}
impl Preview {
    pub fn new(graphics: Graphics) -> Self {
        let mut preview = Self {
            input: None,
            graphics,
        };
        if let Ok(handle) = preview.graphics.window().display_handle() {
            if let RawDisplayHandle::Wayland(display) = handle.as_raw() {
                // SAFETY: the display is owned by graphics. The private queue and
                // all guest proxies stay inside Preview and drop before graphics.
                let backend =
                    unsafe { Backend::from_foreign_display(display.display.as_ptr().cast()) };
                match Self::setup(Connection::from_backend(backend)) {
                    Ok(input) => preview.input = Some(input),
                    Err(e) => eprintln!("Относительное движение Wayland недоступно: {e}"),
                }
            }
        }
        preview
    }
    fn setup(conn: Connection) -> Result<(EventQueue<Motion>, Motion), Box<dyn std::error::Error>> {
        let (globals, mut queue) = registry_queue_init::<Motion>(&conn)?;
        let q = queue.handle();
        let manager = globals.bind(&q, 1..=1, ())?;
        let _seat: WlSeat = globals.bind(&q, 5..=5, ())?;
        let mut motion = Motion {
            manager,
            pointer: None,
            delta: (0., 0.),
        };
        queue.roundtrip(&mut motion)?;
        conn.flush()?;
        Ok((queue, motion))
    }
    pub fn poll(&mut self) -> Option<(f64, f64)> {
        let (queue, motion) = self.input.as_mut()?;
        queue.dispatch_pending(motion).ok()?;
        motion.pointer.as_ref()?;
        Some(std::mem::take(&mut motion.delta))
    }
    pub fn graphics(&mut self) -> &mut Graphics {
        &mut self.graphics
    }
}

use crate::Atlas;
use smithay::reexports::winit::{dpi::PhysicalPosition, window::CursorGrabMode};

#[derive(Default)]
pub(super) enum Capture {
    #[default]
    Free,
    Locked,
    // X11 supports confinement and warping instead of a locked pointer.
    Warp {
        anchor: PhysicalPosition<f64>,
        previous: PhysicalPosition<f64>,
    },
    Unsupported,
}

impl Preview {
    pub fn update(&mut self, capture: &mut Capture, state: &mut Atlas) {
        let enabled = state.can_pan();
        let window = self.graphics.window();
        if !enabled {
            if matches!(capture, Capture::Locked | Capture::Warp { .. }) {
                if let Capture::Warp { anchor, .. } = capture {
                    let _ = window.set_cursor_position(*anchor);
                }
                let _ = window.set_cursor_grab(CursorGrabMode::None);
                window.set_cursor_visible(true);
            }
            *capture = Capture::Free;
            return;
        }
        if !matches!(capture, Capture::Free) {
            return;
        }
        let relative = self.poll().is_some(); // discard movement before Win
        let window = self.graphics.window();
        let x11 = window.display_handle().is_ok_and(|h| {
            matches!(
                h.as_raw(),
                RawDisplayHandle::Xlib(_) | RawDisplayHandle::Xcb(_)
            )
        });
        if relative && window.set_cursor_grab(CursorGrabMode::Locked).is_ok() {
            *capture = Capture::Locked;
        } else if x11 && window.set_cursor_grab(CursorGrabMode::Confined).is_ok() {
            let out = state.active_output();
            let origin = state.space.output_geometry(out).unwrap().loc.to_f64();
            let local = (state.seat.get_pointer().unwrap().current_location() - origin)
                .upscale(out.current_scale().fractional_scale());
            let anchor = PhysicalPosition::new(local.x, local.y);
            *capture = Capture::Warp {
                anchor,
                previous: anchor,
            };
        } else {
            *capture = Capture::Unsupported;
            eprintln!("Основной сеанс не поддерживает захват указателя. Для перемещения камеры используйте Win и прокрутку.");
            return;
        }
        window.set_cursor_visible(false);
    }
    pub fn motion(&mut self, state: &mut Atlas, delta: (f64, f64)) {
        if delta == (0., 0.) || !state.can_pan() {
            return;
        }
        let zoom = state.active_output().current_scale().fractional_scale();
        state.relative_motion(
            smithay::utils::Point::from(delta).downscale(zoom),
            state.start_time.elapsed().as_millis() as u32,
        );
    }
    pub fn warp(
        &mut self,
        state: &mut Atlas,
        previous: &mut PhysicalPosition<f64>,
        pos: PhysicalPosition<f64>,
    ) {
        let size = self.graphics.window_size();
        let center = PhysicalPosition::new((size.w / 2) as f64, (size.h / 2) as f64);
        let delta = (pos.x - previous.x, pos.y - previous.y);
        *previous = pos;
        if pos == center {
            return;
        }
        self.motion(state, delta);
        if pos.x < 8. || pos.y < 8. || pos.x >= size.w as f64 - 8. || pos.y >= size.h as f64 - 8. {
            let _ = self.graphics.window().set_cursor_position(center);
        }
    }
}

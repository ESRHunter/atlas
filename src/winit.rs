mod relative;
use smithay::{
    backend::{
        renderer::{damage::OutputDamageTracker, gles::GlesRenderer},
        winit::{self, WinitEvent},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::calloop::EventLoop,
    utils::{Rectangle, Transform},
};

use crate::Atlas;
use relative::{Capture, Preview};
use smithay::backend::input::AbsolutePositionEvent;
use smithay::backend::input::{ButtonState, InputEvent, PointerButtonEvent};
use smithay::reexports::winit::window::{CursorIcon, ResizeDirection};

fn pointer_hint(state: &Atlas, output: &Output) -> (CursorIcon, Option<ResizeDirection>) {
    let pos = state.seat.get_pointer().unwrap().current_location();
    use smithay::wayland::shell::wlr_layer::Layer;
    if state.locked()
        || state.panel_x(pos).is_some()
        || state.layer_at(pos, [Layer::Overlay, Layer::Top]).is_some()
        || state.fullscreen_on(output).is_some()
    {
        return (CursorIcon::Default, None);
    }
    // Leave the client's own corners alone, especially when maximized.
    if state.space.element_under(pos).is_none() {
        let view = state.space.output_geometry(output).unwrap();
        let local = pos - view.loc.to_f64();
        let grip = 12. / output.current_scale().fractional_scale();
        if local.y >= view.size.h as f64 - grip {
            if local.x < grip {
                return (CursorIcon::NeswResize, Some(ResizeDirection::SouthWest));
            }
            if local.x >= view.size.w as f64 - grip {
                return (CursorIcon::NwseResize, Some(ResizeDirection::SouthEast));
            }
        }
    }
    (CursorIcon::Default, None)
}

pub fn init_winit(
    event_loop: &mut EventLoop<Atlas>,
    data: &mut Atlas,
) -> Result<(), Box<dyn std::error::Error>> {
    let state = data;

    let attributes = smithay::reexports::winit::window::Window::default_attributes()
        .with_title("")
        .with_decorations(false)
        .with_inner_size(smithay::reexports::winit::dpi::LogicalSize::new(
            state.config.preview_width as f64,
            state.config.preview_height as f64,
        ));
    let (backend, winit) = winit::init_from_attributes::<GlesRenderer>(attributes)?;

    let mode = Mode {
        size: backend.window_size(),
        refresh: 60_000,
    };

    let output = Output::new(
        "winit".to_string(),
        PhysicalProperties {
            size: (0, 0).into(),
            subpixel: Subpixel::Unknown,
            make: "Smithay".into(),
            model: "Winit".into(),
        },
    );
    let _global = output.create_global::<Atlas>(&state.display_handle);
    output.change_current_state(
        Some(mode),
        Some(Transform::Flipped180),
        None,
        Some((0, 0).into()),
    );
    output.set_preferred(mode);

    state.space.map_output(&output, (0, 0));

    let mut preview = Preview::new(backend);
    let mut capture = Capture::Free;
    let mut hint = CursorIcon::Default;
    let mut host_drag = false;
    let mut damage_tracker = OutputDamageTracker::from_output(&output);

    event_loop
        .handle()
        .insert_source(winit, move |event, _, data| {
            let state = data;

            preview.update(&mut capture, state);
            match event {
                WinitEvent::Resized { size, .. } => {
                    if size.w == 0 || size.h == 0 {
                        return;
                    }
                    output.change_current_state(
                        Some(Mode {
                            size,
                            refresh: 60_000,
                        }),
                        None,
                        None,
                        None,
                    );
                    state.resize_lock(&output);
                    smithay::desktop::layer_map_for_output(&output).arrange();
                }
                WinitEvent::Input(event) => {
                    if let InputEvent::PointerMotionAbsolute {
                        event: ref movement,
                    } = event
                    {
                        match &mut capture {
                            Capture::Locked => return,
                            Capture::Warp { previous, .. } => {
                                preview.warp(state, previous, (movement.x(), movement.y()).into());
                                return;
                            }
                            _ => {}
                        }
                    }
                    let pointer = state.seat.get_pointer().unwrap();
                    if let InputEvent::PointerButton { event: ref button } = event {
                        if button.button_code() == 0x110 {
                            if button.state() == ButtonState::Released && host_drag {
                                host_drag = false;
                                return;
                            }
                            if button.state() == ButtonState::Pressed && !pointer.is_grabbed() {
                                host_drag = false;
                                if let Some(dir) = pointer_hint(state, &output).1 {
                                    if preview.graphics().window().drag_resize_window(dir).is_ok() {
                                        host_drag = true;
                                        return;
                                    }
                                }
                            }
                        }
                    }
                    state.process_input_event(event);
                    if !pointer.is_grabbed() {
                        let icon = pointer_hint(state, &output).0;
                        if hint != icon {
                            preview.graphics().window().set_cursor(icon);
                            hint = icon;
                        }
                    }
                }
                WinitEvent::Redraw => {
                    if let Some(delta) = preview.poll() {
                        if matches!(capture, Capture::Locked) {
                            preview.motion(state, delta);
                        }
                    }
                    let backend = preview.graphics();
                    let size = backend.window_size();
                    if size.w == 0 || size.h == 0 {
                        return;
                    }
                    let damage = Rectangle::from_size(size);
                    state.prepare_frame();

                    let capture = {
                        let (renderer, mut framebuffer) = backend.bind().unwrap();
                        let mut border = state.overlay(renderer, &output);
                        if matches!(capture, Capture::Locked | Capture::Warp { .. }) {
                            border.splice(
                                0..0,
                                crate::native::cursor(state, &output)
                                    .into_iter()
                                    .map(crate::panel::Overlay::Solid),
                            );
                        }
                        let clear = if state.locked() || state.fullscreen_on(&output).is_some() {
                            [0., 0., 0., 1.]
                        } else {
                            state.config.background
                        };
                        damage_tracker
                            .render_output(renderer, &mut framebuffer, 0, &border, clear)
                            .unwrap();
                        state.capture(&output, renderer, &framebuffer)
                    };
                    if let Err(err) = backend.submit(Some(&[damage])) {
                        eprintln!("Ошибка вывода: {err}");
                        state.loop_signal.stop();
                        return;
                    }
                    crate::capture::finish(&output, backend.renderer(), capture);

                    state.screen_lock.presented(&output);
                    state.finish_frame(&output);

                    // Ask for redraw to schedule new frame.
                    backend.window().request_redraw();
                }
                WinitEvent::Focus(false) => state.cancel_camera(),
                WinitEvent::CloseRequested => {
                    state.loop_signal.stop();
                }
                _ => (),
            };
            preview.update(&mut capture, state);
        })?;

    Ok(())
}

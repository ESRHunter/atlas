use crate::Atlas;
use smithay::{
    backend::{
        allocator::{
            gbm::{GbmAllocator, GbmBufferFlags, GbmDevice},
            Fourcc,
        },
        drm::{DrmDevice, DrmDeviceFd, DrmEvent, GbmBufferedSurface},
        egl::{EGLContext, EGLDisplay},
        libinput::{LibinputInputBackend, LibinputSessionInterface},
        renderer::{
            damage::OutputDamageTracker,
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                Kind,
            },
            gles::GlesRenderer,
            Bind,
        },
        session::{libseat::LibSeatSession, Event, Session},
        udev::{all_gpus, primary_gpu},
    },
    output::{Mode, Output, PhysicalProperties, Subpixel},
    reexports::{
        calloop::EventLoop,
        drm::control::{connector, Device, ModeTypeFlags},
        input::Libinput,
        rustix::fs::OFlags,
    },
    utils::{DeviceFd, Transform},
};
use std::{cell::RefCell, rc::Rc};

type Error = Box<dyn std::error::Error>;

struct Native {
    drm: DrmDevice,
    renderer: GlesRenderer,
    monitors: Vec<Monitor>,
    active: bool,
}

struct Monitor {
    lock_queued: bool,
    surface: GbmBufferedSurface<GbmAllocator<DrmDeviceFd>, ()>,

    tracker: OutputDamageTracker,
    output: Output,
}

fn select_displays(
    drm: &mut DrmDevice,
    config: &crate::config::Monitors,
) -> Result<Vec<(smithay::backend::drm::DrmSurface, Output)>, Error> {
    let mut selected = Vec::new();
    let resources = drm.resource_handles()?;
    'connector: for &handle in resources.connectors() {
        let info = drm.get_connector(handle, true)?;
        if info.state() != connector::State::Connected {
            continue;
        }
        let name = info.to_string();
        if config.disabled.contains(&name) {
            continue;
        }
        let requested = config.modes.get(&name);
        let Some(mode) = info
            .modes()
            .iter()
            .find(|m| {
                let (w, h) = m.size();
                requested.is_some_and(|r| r == &format!("{w}x{h}"))
            })
            .or_else(|| {
                info.modes()
                    .iter()
                    .find(|m| m.mode_type().contains(ModeTypeFlags::PREFERRED))
            })
            .or_else(|| info.modes().first())
            .copied()
        else {
            continue;
        };
        for encoder in info.encoders() {
            let encoder = drm.get_encoder(*encoder)?;
            for crtc in resources.filter_crtcs(encoder.possible_crtcs()) {
                if selected
                    .iter()
                    .any(|(s, _): &(smithay::backend::drm::DrmSurface, Output)| s.crtc() == crtc)
                {
                    continue;
                }
                let Ok(surface) = drm.create_surface(crtc, mode, &[handle]) else {
                    continue;
                };
                let (w, h) = info.size().unwrap_or_default();
                let output = Output::new(
                    name.clone(),
                    PhysicalProperties {
                        size: (w as i32, h as i32).into(),
                        subpixel: Subpixel::Unknown,
                        make: "Unknown".into(),
                        model: info.to_string(),
                    },
                );
                let mode = Mode::from(mode);
                output.change_current_state(
                    Some(mode),
                    Some(Transform::Normal),
                    None,
                    Some((0, 0).into()),
                );
                output.set_preferred(mode);
                selected.push((surface, output));
                continue 'connector;
            }
        }
    }
    if !selected.is_empty() {
        selected.sort_by_key(|(_, o)| {
            config
                .order
                .iter()
                .position(|name| name == &o.name())
                .unwrap_or(usize::MAX)
        });
        return Ok(selected);
    }
    Err("Нет подключённого монитора с доступным контроллером DRM".into())
}

pub fn init(events: &mut EventLoop<Atlas>, data: &mut Atlas) -> Result<(), Error> {
    let (mut session, notifier) = LibSeatSession::new()?;
    let seat = session.seat();
    let path = primary_gpu(&seat)?
        .or_else(|| all_gpus(&seat).ok()?.into_iter().next())
        .ok_or("Нет устройства DRM")?;
    let fd = DrmDeviceFd::new(DeviceFd::from(session.open(
        &path,
        OFlags::RDWR | OFlags::CLOEXEC | OFlags::NONBLOCK | OFlags::NOCTTY,
    )?));
    let (mut drm, drm_events) = DrmDevice::new(fd.clone(), true)?;
    let displays = select_displays(&mut drm, &data.config.monitors)?;
    let gbm = GbmDevice::new(fd)?;
    // The allocator retains the GBM device for the lifetime of the EGL renderer.
    let display = unsafe { EGLDisplay::new(gbm.clone())? };
    let context = EGLContext::new(&display)?;
    // This context is used only by the renderer on the event loop thread.
    let renderer = unsafe { GlesRenderer::new(context)? };
    let mut monitors = Vec::new();
    let mut left = 0;
    for (surface, output) in displays {
        let allocator = GbmAllocator::new(
            gbm.clone(),
            GbmBufferFlags::RENDERING | GbmBufferFlags::SCANOUT,
        );
        let surface = GbmBufferedSurface::new(
            surface,
            allocator,
            &[Fourcc::Xrgb8888, Fourcc::Argb8888],
            display.dmabuf_render_formats().iter().copied(),
        )?;
        output.change_current_state(None, None, None, Some((left, 0).into()));
        output.create_global::<Atlas>(&data.display_handle);
        data.space.map_output(&output, (left, 0));
        let size = data.space.output_geometry(&output).unwrap().size;
        println!("{}  {}x{}  x={left}", output.name(), size.w, size.h);
        if left == 0 {
            data.seat
                .get_pointer()
                .unwrap()
                .set_location((size.w as f64 / 2., size.h as f64 / 2.).into());
        }
        left += size.w;
        let tracker = OutputDamageTracker::from_output(&output);
        monitors.push(Monitor {
            lock_queued: false,
            surface,
            tracker,
            output,
        });
    }
    let native = Rc::new(RefCell::new(Native {
        drm,
        renderer,
        monitors,
        active: session.is_active(),
    }));
    let seat_backend = native.clone();
    let mut input =
        Libinput::new_with_udev::<LibinputSessionInterface<LibSeatSession>>(session.clone().into());
    input
        .udev_assign_seat(&seat)
        .map_err(|_| "libinput не смог подключить устройства ввода")?;
    data.session = Some(session);
    events.handle().insert_source(
        LibinputInputBackend::new(input.clone()),
        |mut event, _, data| {
            if let smithay::backend::input::InputEvent::DeviceAdded { device } = &mut event {
                if device.config_tap_finger_count() > 0 {
                    let _ = device.config_tap_set_enabled(true);
                }
            }
            data.process_input_event(event);
        },
    )?;
    events
        .handle()
        .insert_source(notifier, move |event, _, data| {
            let mut backend = seat_backend.borrow_mut();
            let native = &mut *backend;
            match event {
                Event::PauseSession => {
                    data.cancel_camera();
                    native.active = false;
                    input.suspend();
                    native.drm.pause();
                }
                Event::ActivateSession => {
                    if input.resume().is_err() || native.drm.activate(true).is_err() {
                        eprintln!("Не удалось возобновить сеанс Atlas");
                        data.loop_signal.stop();
                        return;
                    }
                    native.active = true;
                    for monitor in &mut native.monitors {
                        monitor.surface.reset_buffers();
                        monitor.submit_next(&mut native.renderer, data);
                    }
                }
            }
        })?;
    let page_flip = native.clone();
    events
        .handle()
        .insert_source(drm_events, move |event, _, data| {
            let mut backend = page_flip.borrow_mut();
            let native = &mut *backend;
            match event {
                DrmEvent::VBlank(crtc) if native.active => {
                    if let Some(monitor) = native
                        .monitors
                        .iter_mut()
                        .find(|m| m.surface.crtc() == crtc)
                    {
                        monitor.submit_next(&mut native.renderer, data);
                    }
                }
                DrmEvent::Error(e) => {
                    eprintln!("DRM: {e}");
                    data.loop_signal.stop();
                }
                _ => {}
            }
        })?;
    let mut backend = native.borrow_mut();
    let native = &mut *backend;
    if native.active {
        for monitor in &mut native.monitors {
            monitor.draw(&mut native.renderer, data)?;
        }
    }
    Ok(())
}

impl Monitor {
    fn submit_next(&mut self, renderer: &mut GlesRenderer, state: &mut Atlas) {
        if let Err(e) = self
            .surface
            .frame_submitted()
            .map_err(Error::from)
            .and_then(|_| {
                if self.lock_queued {
                    state.screen_lock.presented(&self.output);
                }
                self.draw(renderer, state)
            })
        {
            eprintln!("Ошибка вывода кадра: {e}");
            state.loop_signal.stop();
        }
    }

    fn draw(&mut self, renderer: &mut GlesRenderer, state: &mut Atlas) -> Result<(), Error> {
        state.prepare_frame();
        let mut elements = cursor(state, &self.output, renderer);
        elements.extend(state.overlay(renderer, &self.output));
        let (mut buffer, age) = self.surface.next_buffer()?;
        let (sync, capture) = {
            let mut frame = renderer.bind(&mut buffer)?;
            let isolated = state.locked() || state.fullscreen_on(&self.output).is_some();
            let clear = if isolated {
                [0., 0., 0., 1.]
            } else {
                state.config.background
            };
            let sync = self
                .tracker
                .render_output(
                    renderer,
                    &mut frame,
                    if isolated { 0 } else { age as usize },
                    &elements,
                    clear,
                )?
                .sync;
            (sync, state.capture(&self.output, renderer, &frame))
        };
        self.lock_queued = state.locked();
        self.surface.queue_buffer(Some(sync), None, ())?;
        crate::capture::finish(&self.output, renderer, capture);
        state.finish_frame(&self.output);
        Ok(())
    }
}

pub fn arrow() -> Result<MemoryRenderBuffer, Error> {
    let mut image = cairo::ImageSurface::create(cairo::Format::ARgb32, 24, 28)?;
    let ctx = cairo::Context::new(&image)?;
    ctx.move_to(2., 2.);
    for (x, y) in [
        (2., 21.),
        (7., 16.),
        (11., 25.),
        (15., 23.),
        (11., 15.),
        (19., 15.),
    ] {
        ctx.line_to(x, y);
    }
    ctx.close_path();
    ctx.set_source_rgb(1., 1., 1.);
    ctx.fill_preserve()?;
    ctx.set_line_join(cairo::LineJoin::Round);
    ctx.set_line_width(1.6);
    ctx.set_source_rgb(0.06, 0.06, 0.06);
    ctx.stroke()?;
    drop(ctx);
    let buffer = MemoryRenderBuffer::from_slice(
        &image.data()?,
        Fourcc::Argb8888,
        (24, 28),
        1,
        Transform::Normal,
        None,
    );
    Ok(buffer)
}

pub fn cursor(
    state: &Atlas,
    output: &Output,
    renderer: &mut GlesRenderer,
) -> Vec<crate::panel::Overlay> {
    use crate::panel::Overlay;
    use smithay::{
        backend::renderer::element::{
            surface::{render_elements_from_surface_tree, WaylandSurfaceRenderElement},
            utils::RescaleRenderElement,
            Element,
        },
        input::pointer::{CursorImageStatus, CursorImageSurfaceData},
        reexports::wayland_server::Resource,
        wayland::compositor::with_states,
    };
    let pointer = state.seat.get_pointer().unwrap();
    let base = state.space.output_geometry(output).unwrap().loc.to_f64();
    let scale = output.current_scale().fractional_scale();
    let pos = (pointer.current_location() - base)
        .to_physical(scale)
        .to_i32_round::<i32>();
    if !state.locked() && pointer.current_focus().is_some() {
        match &state.cursor_image {
            CursorImageStatus::Hidden => return vec![],
            CursorImageStatus::Surface(surface) if surface.is_alive() => {
                let hotspot = with_states(surface, |s| {
                    s.data_map
                        .get::<CursorImageSurfaceData>()
                        .map(|data| data.lock().unwrap().hotspot)
                        .unwrap_or_default()
                });
                let loc = (pos.x - hotspot.x, pos.y - hotspot.y);
                let parts: Vec<WaylandSurfaceRenderElement<GlesRenderer>> =
                    render_elements_from_surface_tree(renderer, surface, loc, 1., 1., Kind::Cursor);
                if !parts.is_empty() {
                    return parts
                        .into_iter()
                        .map(|el| {
                            let desired = el.geometry(1.0.into());
                            let actual = el.geometry(scale.into()).size;
                            let factor = (
                                desired.size.w as f64 / actual.w.max(1) as f64,
                                desired.size.h as f64 / actual.h.max(1) as f64,
                            );
                            Overlay::Cursor(RescaleRenderElement::from_element(
                                el,
                                desired.loc,
                                factor,
                            ))
                        })
                        .collect();
                }
            }
            _ => {}
        }
    }
    let origin = pos - smithay::utils::Point::from((2, 2));
    let Ok(el) = MemoryRenderBufferRenderElement::from_buffer(
        renderer,
        origin.to_f64(),
        &state.arrow,
        None,
        None,
        None,
        Kind::Cursor,
    ) else {
        return vec![];
    };
    let actual = el.geometry(scale.into()).size;
    let desired = el.geometry(1.0.into()).size;
    let factor = (
        desired.w as f64 / actual.w.max(1) as f64,
        desired.h as f64 / actual.h.max(1) as f64,
    );
    vec![Overlay::Bar(RescaleRenderElement::from_element(
        el, origin, factor,
    ))]
}

use crate::{places::Action, Atlas};
use cairo::{Context, Format, ImageSurface};
use pangocairo::{
    functions::{create_layout, show_layout},
    glib::DateTime,
    pango,
};
use smithay::{
    backend::{
        allocator::Fourcc,
        renderer::{
            element::{
                memory::{MemoryRenderBuffer, MemoryRenderBufferRenderElement},
                solid::SolidColorRenderElement,
                surface::WaylandSurfaceRenderElement,
                utils::RescaleRenderElement,
                AsRenderElements, Element, Kind,
            },
            gles::GlesRenderer,
        },
    },
    output::Output,
    utils::{Logical, Point, Transform},
};
use std::{
    collections::HashMap,
    ops::Range,
    time::{Duration, Instant},
};

smithay::backend::renderer::element::render_elements! {
    pub Overlay<=GlesRenderer>;
    Cursor=RescaleRenderElement<WaylandSurfaceRenderElement<GlesRenderer>>,
    Surface=WaylandSurfaceRenderElement<GlesRenderer>,
    Window=smithay::backend::renderer::element::Wrap<WaylandSurfaceRenderElement<GlesRenderer>>,
    Rounded=crate::rounded::Rounded,
    Outline=smithay::backend::renderer::gles::element::PixelShaderElement,
    Panel=MemoryRenderBufferRenderElement<GlesRenderer>,
    Bar=RescaleRenderElement<MemoryRenderBufferRenderElement<GlesRenderer>>,
    Solid=SolidColorRenderElement,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Position {
    #[default]
    Top,
    Bottom,
    Left,
    Right,
    Off,
}
impl Position {
    fn vertical(self) -> bool {
        matches!(self, Self::Left | Self::Right)
    }
    fn origin(self, w: i32, h: i32, bar: i32) -> (i32, i32) {
        match self {
            Self::Bottom => (0, h - bar),
            Self::Right => (w - bar, 0),
            _ => (0, 0),
        }
    }
    fn hit(self, w: i32, h: i32, bar: i32, x: i32, y: i32) -> Option<i32> {
        if self == Self::Off || !(0..w).contains(&x) || !(0..h).contains(&y) {
            return None;
        }
        let (ox, oy) = self.origin(w, h, bar);
        let (along, across) = if self.vertical() {
            (y, x - ox)
        } else {
            (x, y - oy)
        };
        (0..bar).contains(&across).then_some(along)
    }
    pub fn reserve(self, view: &mut crate::windows::Rect, bar: i32) {
        if self == Self::Off {
            return;
        }
        if self.vertical() {
            let amount = bar.min(view.size.w - 1).max(0);
            if self == Self::Left {
                view.loc.x += amount;
            }
            view.size.w -= amount;
        } else {
            let amount = bar.min(view.size.h - 1).max(0);
            if self == Self::Top {
                view.loc.y += amount;
            }
            view.size.h -= amount;
        }
    }
}

type Color = [f32; 4];

#[derive(Default)]
pub struct Panel {
    radios: crate::radios::Monitor,
    outputs: HashMap<String, Bar>,
    status: Option<(Instant, String, Option<i32>)>,
    pub pressed: Option<u32>,
}
#[derive(PartialEq)]
struct Model {
    width: i32,
    places: [usize; 9],
    active: Option<usize>,
    windows: Vec<(u32, String, bool)>,
    layout: String,
    clock: String,
    battery: Option<i32>,
    radios: crate::radios::Status,
}
#[derive(Clone, Copy)]
enum Button {
    Menu,
    Wifi,
    Bluetooth,
    Volume,
    Brightness,
    Language,
    Place(usize),
    Task(u32),
    Overview,
}
struct Bar {
    model: Model,
    buffer: MemoryRenderBuffer,
    hits: Vec<(Range<i32>, Button)>,
}
impl Panel {
    pub fn clear(&mut self) {
        self.outputs.clear();
        self.status = None;
    }
}
fn color(ctx: &Context, c: Color) {
    ctx.set_source_rgb(c[0] as f64, c[1] as f64, c[2] as f64);
}
fn battery() -> Option<i32> {
    std::fs::read_dir("/sys/class/power_supply")
        .ok()?
        .flatten()
        .find_map(|e| {
            std::fs::read_to_string(e.path().join("capacity"))
                .ok()?
                .trim()
                .parse()
                .ok()
        })
}

fn radio_icon(
    ctx: &Context,
    x: i32,
    h: i32,
    wifi: bool,
    link: crate::radios::Link,
    cfg: &crate::config::Panel,
) -> Result<(), cairo::Error> {
    use crate::radios::Link;
    let connected = matches!(link, Link::Connected(_));
    ctx.save()?;
    ctx.translate(x as f64 + 16., (h / 2) as f64);
    ctx.set_line_cap(cairo::LineCap::Round);
    ctx.set_line_join(cairo::LineJoin::Round);
    ctx.set_line_width(1.7);
    let muted = cfg.muted;
    let dim = |ctx: &Context| {
        ctx.set_source_rgba(muted[0] as f64, muted[1] as f64, muted[2] as f64, 0.45)
    };
    color(ctx, if connected { cfg.text } else { muted });
    if wifi {
        ctx.arc(0., 5., 1.5, 0., std::f64::consts::TAU);
        ctx.fill()?;
        for (radius, threshold) in [(5., 1), (9., 35), (13., 68)] {
            if matches!(link, Link::Connected(Some(level)) if level >= threshold) {
                color(ctx, cfg.text);
            } else {
                dim(ctx);
            }
            ctx.arc(0., 5., radius, -2.35, -0.79);
            ctx.stroke()?;
        }
    } else {
        ctx.move_to(-6., -5.);
        for (a, b) in [(4., 4.), (-1., 8.), (-1., -8.), (4., -4.), (-6., 5.)] {
            ctx.line_to(a, b);
        }
        ctx.stroke()?;
        if let Link::Connected(Some(level)) = link {
            for i in 0..3 {
                if level >= i * 33 {
                    color(ctx, cfg.text);
                } else {
                    dim(ctx);
                }
                ctx.rectangle(
                    6. + i as f64 * 2.5,
                    5. - i as f64 * 3.,
                    1.6,
                    3. + i as f64 * 3.,
                );
                ctx.fill()?;
            }
        }
    }
    match link {
        Link::Unavailable | Link::Off => {
            ctx.move_to(-9., -8.);
            ctx.line_to(9., 8.);
            color(ctx, cfg.background);
            ctx.set_line_width(4.);
            ctx.stroke_preserve()?;
            color(ctx, muted);
            ctx.set_line_width(1.6);
            ctx.stroke()?;
        }
        Link::Idle => {
            color(ctx, muted);
            ctx.arc(9., 5., 2.2, 0., std::f64::consts::TAU);
            ctx.stroke()?;
        }
        Link::Connected(None) => {
            color(ctx, cfg.text);
            ctx.arc(9., 5., 2.4, 0., std::f64::consts::TAU);
            ctx.fill()?;
        }
        _ => {}
    }
    ctx.restore()
}

fn level_icon(
    ctx: &Context,
    x: i32,
    h: i32,
    brightness: bool,
    muted: bool,
) -> Result<(), cairo::Error> {
    ctx.save()?;
    ctx.translate(x as f64 + 13., (h / 2) as f64);
    ctx.set_line_width(1.6);
    ctx.set_line_cap(cairo::LineCap::Round);
    if brightness {
        ctx.arc(0., 0., 3.8, 0., std::f64::consts::TAU);
        ctx.stroke()?;
        for _ in 0..8 {
            ctx.move_to(6.5, 0.);
            ctx.line_to(8., 0.);
            ctx.stroke()?;
            ctx.rotate(std::f64::consts::FRAC_PI_4);
        }
    } else {
        ctx.move_to(-8., -3.);
        for (x, y) in [(-5., -3.), (-1., -7.), (-1., 7.), (-5., 3.), (-8., 3.)] {
            ctx.line_to(x, y);
        }
        ctx.close_path();
        ctx.fill()?;
        if muted {
            ctx.move_to(2., -3.);
            ctx.line_to(8., 3.);
            ctx.move_to(2., 3.);
            ctx.line_to(8., -3.);
            ctx.stroke()?;
        } else {
            for r in [5., 8.] {
                ctx.arc(-1., 0., r, -0.75, 0.75);
                ctx.stroke()?;
            }
        }
    }
    ctx.restore()
}

impl Bar {
    fn draw(
        model: Model,
        cfg: &crate::config::Panel,
        accent: Color,
    ) -> Result<Self, Box<dyn std::error::Error>> {
        let h = cfg.height;
        let width = model.width;
        let (bw, bh) = if cfg.position.vertical() {
            (h, width)
        } else {
            (width, h)
        };
        let mut image = ImageSurface::create(Format::ARgb32, bw, bh)?;
        let ctx = Context::new(&image)?;
        color(&ctx, cfg.background);
        ctx.paint()?;
        if cfg.position.vertical() {
            ctx.translate(h as f64, 0.);
            ctx.rotate(std::f64::consts::FRAC_PI_2);
        }
        let layout = create_layout(&ctx);
        layout.set_font_description(Some(&pango::FontDescription::from_string(&cfg.font)));
        layout.set_ellipsize(pango::EllipsizeMode::End);
        layout.set_single_paragraph_mode(true);
        let text = |label: &str, x: i32, w: i32, ink: Color| {
            if w <= 0 {
                return;
            }
            layout.set_text(label);
            layout.set_width(w * pango::SCALE);
            let (tw, th) = layout.pixel_size();
            color(&ctx, ink);
            ctx.move_to((x + (w - tw) / 2) as f64, ((h - th) / 2) as f64);
            show_layout(&ctx, &layout);
        };
        let mut hits = vec![(0..38, Button::Menu)];
        color(&ctx, accent);
        for x in [13, 20] {
            for y in [h / 2 - 6, h / 2 + 1] {
                ctx.rectangle(x as f64, y as f64, 5., 5.);
            }
        }
        ctx.fill()?;
        let mut left = 41;
        let mut right = width - 9;
        let clock_width = (model.clock.chars().count() as i32 * 9 + 10).min(width / 3);
        right -= clock_width;
        text(&model.clock, right, clock_width, cfg.text);
        hits.push((right..width, Button::Overview));
        if width >= 150 {
            right -= 40;
            text(&model.layout, right, 40, cfg.muted);
            hits.push((right..right + 40, Button::Language));
            if width >= 240 {
                for (button, link) in [
                    (Button::Bluetooth, model.radios.bluetooth),
                    (Button::Wifi, model.radios.wifi),
                ] {
                    right -= 32;
                    radio_icon(&ctx, right, h, matches!(button, Button::Wifi), link, cfg)?;
                    hits.push((right..right + 32, button));
                }
            }
            if width >= 300 {
                let cell = if width >= 690 { 68 } else { 29 };
                for (button, value, muted) in [
                    (
                        Button::Volume,
                        model.radios.volume.map(|v| v.0),
                        model.radios.volume.is_none_or(|v| v.1),
                    ),
                    (Button::Brightness, model.radios.brightness, false),
                ] {
                    right -= cell;
                    color(&ctx, if value.is_some() { cfg.text } else { cfg.muted });
                    level_icon(&ctx, right, h, matches!(button, Button::Brightness), muted)?;
                    if cell > 29 {
                        let label = value.map_or_else(|| "—".into(), |v| format!("{v}%"));
                        text(&label, right + 23, cell - 23, cfg.muted);
                    }
                    hits.push((right..right + cell, button));
                }
            }
            if let Some(percent) = model.battery.filter(|_| width > 375) {
                right -= 54;
                text(&format!("{percent}%"), right, 54, cfg.muted);
            }
        }
        let count = if right >= 330 {
            9
        } else if right >= 235 {
            5
        } else {
            0
        };
        let first = model
            .active
            .unwrap_or_default()
            .saturating_add(1)
            .saturating_sub(count);
        for (index, n) in model.places.iter().enumerate().skip(first).take(count) {
            let active = model.active == Some(index);
            let ink = if active {
                accent
            } else if *n > 0 {
                cfg.text
            } else {
                cfg.muted
            };
            text(&(index + 1).to_string(), left, 22, ink);
            if *n > 0 {
                color(&ctx, ink);
                let len = if active { 14. } else { 4. };
                ctx.rectangle((left + 11) as f64 - len / 2., (h - 3) as f64, len, 2.);
                ctx.fill()?;
            }
            hits.push((left..left + 22, Button::Place(index)));
            left += 22;
        }
        left += 10;
        right -= 10;
        let slots = model
            .windows
            .len()
            .min(((right - left).max(0) / 48) as usize);
        let cell = ((right - left) / slots.max(1) as i32).min(170);
        let mut start = ((width - cell * slots as i32) / 2)
            .clamp(left, (right - cell * slots as i32).max(left));
        let offset = model
            .windows
            .iter()
            .position(|w| w.2)
            .unwrap_or(0)
            .saturating_add(1)
            .saturating_sub(slots);
        for (id, label, active) in model.windows.iter().skip(offset).take(slots) {
            text(
                label,
                start + 7,
                cell - 14,
                if *active { accent } else { cfg.text },
            );
            if *active {
                color(&ctx, accent);
                ctx.rectangle((start + 8) as f64, (h - 2) as f64, (cell - 16) as f64, 2.);
                ctx.fill()?;
            }
            hits.push((start..start + cell, Button::Task(*id)));
            start += cell;
        }
        drop(ctx);
        let buffer = MemoryRenderBuffer::from_slice(
            &image.data()?,
            Fourcc::Argb8888,
            (bw, bh),
            1,
            Transform::Normal,
            None,
        );
        Ok(Self {
            model,
            buffer,
            hits,
        })
    }
}

impl Atlas {
    pub fn panel_height(&self, output: &Output) -> i32 {
        if self.shell.builtin && self.config.panel.position != Position::Off {
            (self.config.panel.height as f64 / output.current_scale().fractional_scale()).ceil()
                as i32
        } else {
            0
        }
    }

    pub fn overlay(&mut self, renderer: &mut GlesRenderer, output: &Output) -> Vec<Overlay> {
        let mut elements = vec![];
        let scale = output.current_scale().fractional_scale();
        if self.locked() {
            if let Some(s) = self.screen_lock.surface(output) {
                elements =
                    smithay::backend::renderer::element::surface::render_elements_from_surface_tree(
                        renderer,
                        s.wl_surface(),
                        (0, 0),
                        scale,
                        1.,
                        Kind::Unspecified,
                    );
            }
            return elements;
        }
        if let Some(window) = self.fullscreen_on(output) {
            let map = smithay::desktop::layer_map_for_output(output);
            for layer in map
                .layers_on(smithay::wayland::shell::wlr_layer::Layer::Overlay)
                .rev()
            {
                if let Some(rect) = map.layer_geometry(layer) {
                    elements.extend(layer.render_elements::<Overlay>(
                        renderer,
                        rect.loc.to_physical_precise_round(scale),
                        scale.into(),
                        1.,
                    ));
                }
            }
            let loc = (self.space.element_location(&window).unwrap()
                - self.space.output_geometry(output).unwrap().loc
                - window.geometry().loc)
                .to_physical_precise_round(scale);
            elements.extend(window.render_elements::<Overlay>(renderer, loc, scale.into(), 1.));
            return elements;
        }
        if self.shell.builtin && self.config.panel.position != Position::Off {
            let config = &self.config.panel;
            let size = output.current_mode().unwrap().size;
            let (ox, oy) = config.position.origin(size.w, size.h, config.height);
            if self
                .panel
                .status
                .as_ref()
                .is_none_or(|(last, ..)| last.elapsed() >= Duration::from_secs(1))
            {
                let clock = DateTime::now_local()
                    .and_then(|d| d.format(&config.clock))
                    .map(|t| t.to_string())
                    .unwrap_or_default();
                self.panel.status = Some((Instant::now(), clock, battery()));
            }
            let (_, clock, battery) = self.panel.status.as_ref().unwrap();
            let index = self
                .seat
                .get_keyboard()
                .unwrap()
                .modifier_state()
                .serialized
                .layout_effective as usize;
            let model = Model {
                width: if config.position.vertical() {
                    size.h
                } else {
                    size.w
                },
                places: self.places.groups.each_ref().map(Vec::len),
                active: self.places.active,
                windows: self
                    .protocols
                    .tasks
                    .iter()
                    .filter(|t| Some(t.desktop) == self.places.active)
                    .map(|t| {
                        let name = if t.app.is_empty() {
                            t.title.as_str()
                        } else {
                            t.app.rsplit('.').next().unwrap()
                        };
                        (
                            t.id,
                            if t.mode.minimized {
                                format!("– {name}")
                            } else {
                                name.to_string()
                            },
                            t.focused,
                        )
                    })
                    .collect(),
                layout: self
                    .config
                    .layout
                    .split(',')
                    .nth(index)
                    .unwrap_or("")
                    .to_uppercase(),
                clock: clock.clone(),
                battery: *battery,
                radios: self.panel.radios.status(),
            };
            let name = output.name();
            if self
                .panel
                .outputs
                .get(&name)
                .is_none_or(|bar| bar.model != model)
            {
                match Bar::draw(model, config, self.config.accent) {
                    Ok(bar) => {
                        self.panel.outputs.insert(name.clone(), bar);
                    }
                    Err(e) => eprintln!("Панель: {e}"),
                }
            }
            if let Some(bar) = self.panel.outputs.get(&name) {
                if let Ok(el) = MemoryRenderBufferRenderElement::from_buffer(
                    renderer,
                    (ox as f64, oy as f64),
                    &bar.buffer,
                    None,
                    None,
                    None,
                    Kind::Unspecified,
                ) {
                    // The damage tracker applies desktop zoom even to memory buffers.
                    // Correct both axes after rounding, keeping the bar in physical pixels.
                    let actual = el.geometry(scale.into()).size;
                    let desired = el.geometry(1.0.into()).size;
                    let factor = (
                        desired.w as f64 / actual.w.max(1) as f64,
                        desired.h as f64 / actual.h.max(1) as f64,
                    );
                    elements.push(Overlay::Bar(RescaleRenderElement::from_element(
                        el,
                        (ox, oy).into(),
                        factor,
                    )));
                }
            }
        }
        let mut tiles = crate::rounded::Tiles::new(self, renderer, output);
        if let Some(border) = tiles.border.take() {
            elements.push(Overlay::Outline(border));
        } else {
            elements.extend(
                crate::drawing::focus_border(self, output)
                    .into_iter()
                    .map(Overlay::Solid),
            );
        }
        if let Ok(scene) =
            smithay::desktop::space::space_render_elements(renderer, [&self.space], output, 1.)
        {
            use smithay::desktop::space::SpaceRenderElements;
            elements.extend(scene.into_iter().filter_map(|element| match element {
                SpaceRenderElements::Surface(s) => Some(Overlay::Surface(s)),
                SpaceRenderElements::Element(w) => Some(tiles.wrap(w)),
                _ => None,
            }));
        }
        elements.extend(
            self.wallpaper
                .element(renderer, output, self.config.wallpaper_mode),
        );
        elements
    }

    pub fn panel_x(&self, pos: Point<f64, Logical>) -> Option<i32> {
        if !self.shell.builtin {
            return None;
        }
        let output = self.output_at(pos);
        if self.fullscreen_on(output).is_some() {
            return None;
        }
        let view = self.space.output_geometry(output)?;
        let local = (pos - view.loc.to_f64()).upscale(output.current_scale().fractional_scale());
        let size = output.current_mode()?.size;
        self.config.panel.position.hit(
            size.w,
            size.h,
            self.config.panel.height,
            local.x.floor() as i32,
            local.y.floor() as i32,
        )
    }

    pub fn panel_click(&mut self, x: i32, button: u32, time: u32) {
        let Some(bar) = self.panel.outputs.get(&self.active_output().name()) else {
            return;
        };
        let Some(&(_, action)) = bar.hits.iter().find(|(range, _)| range.contains(&x)) else {
            return;
        };
        match action {
            Button::Volume if button == 0x111 => self.launch("mute"),
            Button::Wifi | Button::Bluetooth | Button::Volume | Button::Brightness => {
                let mode = match action {
                    Button::Volume => "volume",
                    Button::Brightness => "brightness",
                    Button::Bluetooth => "bluetooth",
                    _ => "wifi",
                };
                if let Err(err) = self.spawn(&["python3".into(), "{tools}".into(), mode.into()]) {
                    self.notify(err.to_string());
                }
            }
            Button::Language => self.navigate(Action::Language, time),
            Button::Menu => self.launch("apps"),
            Button::Place(i) => self.navigate(
                if button == 0x111 {
                    Action::Toggle(i)
                } else {
                    Action::Visit(i)
                },
                time,
            ),
            Button::Task(id) if button == 0x111 => {
                if let Some(w) = self
                    .protocols
                    .tasks
                    .iter()
                    .find(|t| t.id == id)
                    .map(|t| t.window.clone())
                {
                    self.change(
                        &w,
                        crate::windows::Change::Minimize(!self.mode(&w).minimized),
                        None,
                    );
                }
            }
            Button::Task(id) => self.task_action(id, button == 0x112),
            Button::Overview => self.navigate(Action::Overview, time),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Position::*;
    use crate::windows::Rect;
    #[test]
    fn radio_and_language_hits_track_clock_and_orientation() {
        for position in [Top, Bottom, Left, Right] {
            let cfg = crate::config::Panel {
                position,
                ..Default::default()
            };
            let model = super::Model {
                width: 800,
                places: [0; 9],
                active: Some(0),
                windows: vec![],
                layout: "US".into(),
                clock: "12:34".into(),
                battery: None,
                radios: Default::default(),
            };
            let bar = super::Bar::draw(model, &cfg, [1.; 4]).unwrap();
            for (along, wifi) in [(652, true), (684, false)] {
                let (x, y) = position.origin(800, 800, cfg.height);
                let (x, y) = if position.vertical() {
                    (x + 10, along)
                } else {
                    (along, y + 10)
                };
                let offset = position.hit(800, 800, cfg.height, x, y).unwrap();
                assert!(bar.hits.iter().any(|(range, btn)| range.contains(&offset)
                    && matches!(
                        (wifi, btn),
                        (true, super::Button::Wifi) | (false, super::Button::Bluetooth)
                    )));
            }
            assert!(bar
                .hits
                .iter()
                .any(|(r, b)| r.contains(&590) && matches!(b, super::Button::Volume)));
            assert!(bar
                .hits
                .iter()
                .any(|(r, b)| r.contains(&530) && matches!(b, super::Button::Brightness)));
            let (x, y) = position.origin(800, 800, cfg.height);
            let (x, y) = if position.vertical() {
                (x + 10, 716)
            } else {
                (716, y + 10)
            };
            let offset = position.hit(800, 800, cfg.height, x, y).unwrap();
            assert!(bar
                .hits
                .iter()
                .any(|(range, button)| range.contains(&offset)
                    && matches!(button, super::Button::Language)));
        }
    }
    #[test]
    fn edges_and_clicks() {
        for (edge, x, y, expected) in [
            (Top, 110, 5, (0, 28, 800, 572)),
            (Bottom, 110, 599, (0, 0, 800, 572)),
            (Left, 5, 110, (28, 0, 772, 600)),
            (Right, 799, 110, (0, 0, 772, 600)),
            (Off, 110, 5, (0, 0, 800, 600)),
        ] {
            let mut r = Rect::from_size((800, 600).into());
            edge.reserve(&mut r, 28);
            assert_eq!((r.loc.x, r.loc.y, r.size.w, r.size.h), expected);
            assert_eq!(edge.hit(800, 600, 28, x, y), (edge != Off).then_some(110));
            assert_eq!(edge.hit(800, 600, 28, 300, 300), None);
        }
    }
}

use crate::Atlas;
use smithay::{
    desktop::Window,
    output::{Output, Scale},
    utils::{Logical, Point, Rectangle},
};
type Rect = Rectangle<i32, Logical>;

fn clamp(point: Point<f64, Logical>, views: impl Iterator<Item = Rect>) -> Point<f64, Logical> {
    views
        .map(|r| {
            Point::from((
                point
                    .x
                    .clamp(r.loc.x as f64, (r.loc.x + r.size.w - 1) as f64),
                point
                    .y
                    .clamp(r.loc.y as f64, (r.loc.y + r.size.h - 1) as f64),
            ))
        })
        .min_by(|a, b| {
            let distance = |p: &Point<f64, Logical>| (p.x - point.x).hypot(p.y - point.y);
            distance(a).total_cmp(&distance(b))
        })
        .unwrap_or(point)
}

impl Atlas {
    pub fn work_area(&self, output: &Output) -> Rect {
        let mut view = self.space.output_geometry(output).unwrap();
        let zone = smithay::desktop::layer_map_for_output(output).non_exclusive_zone();
        if !zone.is_empty() {
            view.loc += zone.loc;
            view.size = zone.size;
        }
        let bar = self.panel_height(output);
        self.config.panel.position.reserve(&mut view, bar);
        view
    }

    pub fn active_output(&self) -> &Output {
        self.output_at(self.seat.get_pointer().unwrap().current_location())
    }

    pub fn output_at(&self, p: Point<f64, Logical>) -> &Output {
        self.space
            .outputs()
            .find(|o| self.space.output_geometry(o).unwrap().to_f64().contains(p))
            .unwrap_or_else(|| self.space.outputs().next().unwrap())
    }

    pub fn clamp_pointer(&self, p: Point<f64, Logical>) -> Point<f64, Logical> {
        clamp(
            p,
            self.space
                .outputs()
                .filter_map(|o| self.space.output_geometry(o)),
        )
    }

    pub fn move_window(&mut self, window: Window, loc: Point<i32, Logical>) {
        if let Some(x) = window.x11_surface() {
            if x.is_override_redirect() {
                return;
            }
            let mut rect = x.geometry();
            rect.loc = loc;
            if x.configure(rect).is_err() {
                return;
            }
        }
        self.space.map_element(window, loc, false);
    }
}

pub fn position_outputs(
    space: &mut smithay::desktop::Space<Window>,
    active: &Output,
    origin: Point<i32, Logical>,
    scale: f64,
) {
    let outputs: Vec<_> = space.outputs().cloned().collect();
    for output in &outputs {
        if output.current_scale().fractional_scale() != scale {
            output.change_current_state(
                None,
                None,
                Some(Scale::Custom {
                    advertised_integer: 1,
                    fractional: scale,
                }),
                None,
            );
        }
    }
    let before: i32 = outputs
        .iter()
        .take_while(|o| *o != active)
        .map(|o| space.output_geometry(o).unwrap().size.w)
        .sum();
    let mut left = origin.x - before;
    for output in outputs {
        space.map_output(&output, (left, origin.y));
        smithay::desktop::layer_map_for_output(&output).arrange();
        left += space.output_geometry(&output).unwrap().size.w;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn cursor_crosses_seam_and_stays_on_screen() {
        let views = [
            Rect::new((-100, 0).into(), (100, 80).into()),
            Rect::new((0, 0).into(), (120, 50).into()),
        ];
        assert_eq!(clamp((5., 10.).into(), views.into_iter()), (5., 10.).into());
        assert_eq!(
            clamp((90., 70.).into(), views.into_iter()),
            (90., 49.).into()
        );
        assert_eq!(
            clamp((-120., 20.).into(), views.into_iter()),
            (-100., 20.).into()
        );
    }

    #[test]
    fn two_outputs_keep_shared_edge_when_zooming_on_second() {
        use smithay::output::{Mode, PhysicalProperties, Subpixel};
        let mut space = smithay::desktop::Space::<Window>::default();
        let create = |name: &str, w, h| {
            let o = Output::new(
                name.into(),
                PhysicalProperties {
                    size: (0, 0).into(),
                    subpixel: Subpixel::Unknown,
                    make: String::new(),
                    model: String::new(),
                },
            );
            o.change_current_state(
                Some(Mode {
                    size: (w, h).into(),
                    refresh: 60000,
                }),
                None,
                None,
                None,
            );
            o
        };
        let left = create("left", 1920, 1080);
        let right = create("right", 1280, 1024);
        space.map_output(&left, (0, 0));
        space.map_output(&right, (1920, 0));
        position_outputs(&mut space, &right, (100, -50).into(), 0.5);
        let a = space.output_geometry(&left).unwrap();
        let b = space.output_geometry(&right).unwrap();
        assert_eq!(a.loc, (-3740, -50).into());
        assert_eq!(a.loc.x + a.size.w, b.loc.x);
        assert_eq!(b.size, (2560, 2048).into());
    }
}

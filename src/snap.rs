use crate::Atlas;
use smithay::{
    desktop::Window,
    utils::{Logical, Point, Rectangle},
};

type Rect = Rectangle<i32, Logical>;

fn nearest(delta: &mut i32, distance: i32, candidates: [i32; 2]) {
    for d in candidates {
        if d.abs() <= distance && d.abs() < delta.abs() {
            *delta = d;
        }
    }
}

fn snap(
    rect: Rect,
    view: Rect,
    others: impl Iterator<Item = Rect>,
    distance: i32,
    inset: i32,
) -> Point<i32, Logical> {
    let (x, y) = (rect.loc.x, rect.loc.y);
    let (right, bottom) = (x + rect.size.w, y + rect.size.h);
    let mut dx = i32::MAX;
    let mut dy = i32::MAX;
    nearest(
        &mut dx,
        distance,
        [
            view.loc.x + inset - x,
            view.loc.x + view.size.w - inset - right,
        ],
    );
    nearest(
        &mut dy,
        distance,
        [
            view.loc.y + inset - y,
            view.loc.y + view.size.h - inset - bottom,
        ],
    );
    for other in others {
        let end_x = other.loc.x + other.size.w;
        let end_y = other.loc.y + other.size.h;
        nearest(&mut dx, distance, [other.loc.x - x, end_x - right]);
        nearest(&mut dy, distance, [other.loc.y - y, end_y - bottom]);
        if bottom > other.loc.y && y < end_y {
            nearest(&mut dx, distance, [other.loc.x - right, end_x - x]);
        }
        if right > other.loc.x && x < end_x {
            nearest(&mut dy, distance, [other.loc.y - bottom, end_y - y]);
        }
    }
    Point::from((
        if dx == i32::MAX { x } else { x + dx },
        if dy == i32::MAX { y } else { y + dy },
    ))
}

impl Atlas {
    pub fn snap_location(
        &self,
        window: &Window,
        pointer: Point<f64, Logical>,
        location: Point<i32, Logical>,
    ) -> Point<i32, Logical> {
        // The grab already holds the pointer lock. Use the coordinates from the motion event.
        let output = self.output_at(pointer);
        let scale = output.current_scale().fractional_scale();
        let view = self.work_area(output);
        let others = self
            .space
            .elements()
            .filter(|w| *w != window)
            .filter_map(|w| self.space.element_geometry(w));
        snap(
            Rectangle::new(location, window.geometry().size),
            view,
            others,
            (self.config.snap_distance as f64 / scale).round() as i32,
            (self.config.border as f64 / scale).ceil() as i32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn snap_to_edges_and_release() {
        let view = Rect::new((-100, 0).into(), (800, 600).into());
        let other = Rect::new((200, 50).into(), (120, 100).into());
        let at = |x, y| {
            snap(
                Rect::new((x, y).into(), (100, 100).into()),
                view,
                [other].into_iter(),
                10,
                1,
            )
        };
        assert_eq!(at(-94, 494), (-99, 499).into());
        assert_eq!(at(93, 80), (100, 80).into());
        assert_eq!(at(87, 80), (87, 80).into());
        assert_eq!(at(197, 300), (200, 300).into());
        assert_eq!(at(224, 300), (220, 300).into());
        assert_eq!(at(93, 54), (100, 50).into());
        assert_eq!(at(93, 300), (93, 300).into());
    }
}

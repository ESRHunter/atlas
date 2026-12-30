use crate::{windows::Rect, Atlas};
use smithay::{
    desktop::Window,
    output::Output,
    reexports::wayland_protocols::xdg::shell::server::xdg_toplevel::State,
    utils::{IsAlive, Logical, Point},
};

#[derive(Clone, Copy, Debug, Default, PartialEq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Layout {
    #[default]
    Floating,
    #[serde(alias = "grid")] // Migrate old configs to split tiles.
    Tile,
}

impl Layout {
    pub fn name(self) -> &'static str {
        match self {
            Self::Floating => "floating",
            Self::Tile => "tile",
        }
    }
}

#[derive(Default)]
pub struct Desktop {
    tiles: Vec<Tile>,
}

struct Tile {
    window: Window,
    output: Output,
    saved: Rect,
    target: Option<Rect>,
    path: Vec<bool>,
}

impl Desktop {
    // Leaf paths encode the split tree: false is left/top, true is right/bottom.
    fn insert(&mut self, mut tile: Tile, focus: Option<&Window>) {
        let parent = self
            .tiles
            .iter()
            .position(|t| t.output == tile.output && Some(&t.window) == focus)
            .or_else(|| self.tiles.iter().rposition(|t| t.output == tile.output));
        tile.path.clear();
        if let Some(index) = parent {
            let path = &mut self.tiles[index].path;
            tile.path.clone_from(path);
            path.push(false);
            tile.path.push(true);
            self.tiles.insert(index + 1, tile);
        } else {
            self.tiles.push(tile);
        }
    }

    fn remove(&mut self, index: usize) -> Tile {
        let tile = self.tiles.remove(index);
        if let Some((_, parent)) = tile.path.split_last() {
            for sibling in &mut self.tiles {
                if sibling.output == tile.output && sibling.path.starts_with(parent) {
                    sibling.path.remove(parent.len());
                }
            }
        }
        tile
    }
}

fn split(area: Rect, horizontal: bool, gap: i32) -> (Rect, Rect) {
    let len = if horizontal { area.size.w } else { area.size.h };
    let gap = gap.min((len - 2).max(0));
    let first = ((len - gap) / 2).max(1);
    let offset = (first + gap).min((len - 1).max(0));
    let mut a = area;
    let mut b = area;
    if horizontal {
        a.size.w = first;
        b.loc.x += offset;
        b.size.w = (len - offset).max(1);
    } else {
        a.size.h = first;
        b.loc.y += offset;
        b.size.h = (len - offset).max(1);
    }
    (a, b)
}

// Skip branches containing only minimized windows, retaining their paths for restore.
fn layout_tiles(
    tiles: &[Tile],
    entries: &mut [(usize, Rect)],
    area: Rect,
    horizontal: bool,
    gap: i32,
) {
    if entries.len() == 1 {
        entries[0].1 = area;
        return;
    }
    let first = &tiles[entries[0].0].path;
    let last = &tiles[entries[entries.len() - 1].0].path;
    let depth = first.iter().zip(last).take_while(|(a, b)| a == b).count();
    let mid = entries.partition_point(|(i, _)| !tiles[*i].path[depth]);
    let (left, right) = entries.split_at_mut(mid);
    let (a, b) = split(area, horizontal, gap);
    layout_tiles(tiles, left, a, !horizontal, gap);
    layout_tiles(tiles, right, b, !horizontal, gap);
}

fn arrange(w: &Window, rect: Rect, tiled: bool) {
    if let Some(t) = w.toplevel() {
        t.with_pending_state(|s| {
            s.size = Some(rect.size);
            for flag in [
                State::TiledLeft,
                State::TiledTop,
                State::TiledRight,
                State::TiledBottom,
            ] {
                if tiled {
                    s.states.set(flag);
                } else {
                    s.states.unset(flag);
                }
            }
        });
        if t.is_initial_configure_sent() {
            t.send_pending_configure();
        }
    } else if let Some(x) = w.x11_surface() {
        let _ = x.configure(rect);
    }
}

impl Atlas {
    pub fn layout(&self) -> Layout {
        self.config.desktop_mode
    }
    pub fn tiled(&self, w: &Window) -> bool {
        self.layout() != Layout::Floating
            && !w.toplevel().is_some_and(|t| t.parent().is_some())
            && !w.x11_surface().is_some_and(|x| {
                x.is_override_redirect() || x.is_popup() || x.is_transient_for().is_some()
            })
    }
    pub fn register_tile(&mut self, w: &Window, saved: Rect) {
        if self.tiled(w) {
            self.add_tile(w.clone(), saved, self.focused_window().as_ref());
        }
    }

    fn add_tile(&mut self, window: Window, saved: Rect, focus: Option<&Window>) {
        let center = saved.loc + Point::from((saved.size.w / 2, saved.size.h / 2));
        let output = self.output_at(center.to_f64()).clone();
        let tile = Tile {
            window,
            output,
            saved,
            target: None,
            path: Vec::new(),
        };
        self.places.desktops[self.places.active.unwrap()].insert(tile, focus);
    }

    fn collect_tiles(&mut self) {
        let i = self.places.active.unwrap();
        let desktop = &mut self.places.desktops[i];
        for index in (0..desktop.tiles.len()).rev() {
            if !desktop.tiles[index].window.alive() {
                desktop.remove(index);
            }
        }
        for w in self.places.groups[i].clone() {
            if !self.tiled(&w) || self.places.desktops[i].tiles.iter().any(|t| t.window == w) {
                continue;
            }
            let Some(mut saved) = self.geometry(&w) else {
                continue;
            };
            if saved.is_empty() {
                saved.size = (self.config.window_width, self.config.window_height).into();
            }
            self.add_tile(w, saved, None);
        }
    }
    pub fn forget_tile(&mut self, w: &Window, restore: bool) {
        let Some(i) = self.desktop(w) else { return };
        let tiles = &mut self.places.desktops[i].tiles;
        let Some(k) = tiles.iter().position(|t| t.window == *w) else {
            return;
        };
        let tile = self.places.desktops[i].remove(k);
        if !restore {
            return;
        }
        let sized = self.mode(w).sized();
        let r = if sized {
            self.geometry(w).unwrap_or(tile.saved)
        } else {
            tile.saved
        };
        arrange(w, r, false);
        if !sized {
            if let Some(hidden) = self.places.hidden.get_mut(w) {
                *hidden = r;
            } else {
                self.space.map_element(w.clone(), r.loc, false);
            }
        }
    }
    pub fn apply_layout(&mut self, old: Layout) {
        let i = self.places.active.unwrap();
        let layout = self.layout();
        if old == layout {
            return;
        }
        let first = self.space.outputs().next().unwrap().clone();
        let pointer = self.seat.get_pointer().unwrap();
        let pos = pointer.current_location();
        let out = self.output_at(pos).clone();
        let scale = first.current_scale().fractional_scale();
        let offset = (pos - self.space.output_geometry(&out).unwrap().loc.to_f64()).upscale(scale);

        if old == Layout::Floating {
            self.collect_tiles();
            self.places.views[i] = Some((self.space.output_geometry(&first).unwrap().loc, scale));
            crate::outputs::position_outputs(&mut self.space, &first, (0, 0).into(), 1.);
        } else if layout == Layout::Floating {
            let (origin, scale) = self.places.views[i].unwrap_or(((0, 0).into(), 1.));
            crate::outputs::position_outputs(&mut self.space, &first, origin, scale);
            let focus = self.focused_window();
            for w in self.places.groups.clone().into_iter().flatten() {
                self.forget_tile(&w, true);
            }
            if let Some(w) = focus {
                self.space.raise_element(&w, false);
            }
        }
        self.reflow();
        let location = self.space.output_geometry(&out).unwrap().loc.to_f64()
            + offset.downscale(out.current_scale().fractional_scale());
        pointer.motion(
            self,
            self.surface_under(location),
            &smithay::input::pointer::MotionEvent {
                location,
                serial: smithay::utils::SERIAL_COUNTER.next_serial(),
                time: self.start_time.elapsed().as_millis() as u32,
            },
        );
        pointer.frame(self);
    }
    pub fn tile_windows(&mut self) {
        let layout = self.layout();
        if layout == Layout::Floating {
            return;
        }
        self.collect_tiles();
        let i = self.places.active.unwrap();
        let mut moved = false;
        for out in self.space.outputs().cloned().collect::<Vec<_>>() {
            let mut area = self.work_area(&out);
            let gap = self.config.tile_gap;
            let inset = gap.min(((area.size.w.min(area.size.h) - 1) / 2).max(0));
            area.loc += Point::from((inset, inset));
            area.size.w = (area.size.w - 2 * inset).max(1);
            area.size.h = (area.size.h - 2 * inset).max(1);
            let tiles = &self.places.desktops[i].tiles;
            let mut entries: Vec<_> = tiles
                .iter()
                .enumerate()
                .filter(|(_, t)| {
                    t.output == out && self.tiled(&t.window) && !self.mode(&t.window).minimized
                })
                .map(|(k, _)| (k, area))
                .collect();
            if entries.is_empty() {
                continue;
            }
            layout_tiles(tiles, &mut entries, area, true, gap);
            for (k, rect) in entries {
                let w = self.places.desktops[i].tiles[k].window.clone();
                let sized = self.mode(&w).sized();
                let tile = &mut self.places.desktops[i].tiles[k];
                if sized {
                    tile.target = None;
                    continue;
                }
                if tile.target != Some(rect) {
                    arrange(&w, rect, true);
                    tile.target = Some(rect);
                }
                if self.space.element_location(&w) != Some(rect.loc) {
                    self.space.map_element(w, rect.loc, false);
                    moved = true;
                }
            }
        }
        if moved {
            if let Some(w) = self.focused_window() {
                self.space.raise_element(&w, false);
            }
            self.refresh_pointer();
        }
    }
    pub fn send_tile(&mut self, w: &Window, out: Output) {
        let desktop = &mut self.places.desktops[self.places.active.unwrap()];
        if let Some(index) = desktop.tiles.iter().position(|t| t.window == *w) {
            let mut tile = desktop.remove(index);
            tile.output = out;
            tile.target = None;
            desktop.insert(tile, None);
        }
    }
    fn adjacent_tile(&self, tiles: &[Tile], index: usize, direction: i32) -> Option<usize> {
        let mut next = index;
        loop {
            next = next.checked_add_signed(direction as isize)?;
            let tile = tiles.get(next)?;
            if tile.output == tiles[index].output
                && self.tiled(&tile.window)
                && !self.mode(&tile.window).minimized
            {
                return Some(next);
            }
        }
    }

    pub fn scroll_columns(&mut self, direction: i32) {
        let out = self.active_output();
        let tiles = &self.places.desktops[self.places.active.unwrap()].tiles;
        let focus = self.focused_window();
        let current = tiles
            .iter()
            .position(|t| t.output == *out && Some(&t.window) == focus.as_ref());
        let next = current
            .and_then(|i| self.adjacent_tile(tiles, i, direction))
            .or_else(|| {
                let mut visible = tiles.iter().enumerate().filter(|(_, t)| {
                    t.output == *out && self.tiled(&t.window) && !self.mode(&t.window).minimized
                });
                if direction > 0 {
                    visible.next()
                } else {
                    visible.next_back()
                }
                .map(|(i, _)| i)
            });
        if let Some(i) = next {
            self.raise_and_focus(&tiles[i].window.clone());
        }
    }

    pub fn focus_column(&mut self, direction: i32) {
        let Some(window) = self.focused_window() else {
            return;
        };
        let tiles = &self.places.desktops[self.places.active.unwrap()].tiles;
        let Some(index) = tiles.iter().position(|t| t.window == window) else {
            return;
        };
        if let Some(next) = self.adjacent_tile(tiles, index, direction) {
            self.raise_and_focus(&tiles[next].window.clone());
        }
    }

    pub fn swap_tile(
        &mut self,
        w: &Window,
        delta: Option<(i32, i32)>,
        pos: Option<Point<f64, Logical>>,
    ) {
        let i = self.places.active.unwrap();
        let tiles = &self.places.desktops[i].tiles;
        let Some(a) = tiles.iter().position(|t| t.window == *w) else {
            return;
        };
        let b = if let Some((x, y)) = delta {
            self.adjacent_tile(tiles, a, if x == 0 { y } else { x })
        } else if let Some(p) = pos {
            tiles.iter().position(|t| {
                t.output == tiles[a].output
                    && !self.mode(&t.window).minimized
                    && t.target.is_some_and(|r| r.to_f64().contains(p))
            })
        } else {
            None
        };
        if let Some(b) = b {
            let tiles = &mut self.places.desktops[i].tiles;
            tiles.swap(a, b);
            let path = std::mem::take(&mut tiles[a].path);
            tiles[a].path = std::mem::replace(&mut tiles[b].path, path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn halves_and_quarters() {
        let area = Rect::from_size((1200, 800).into());
        let (left, right) = split(area, true, 0);
        let (top, bottom) = split(right, false, 0);
        assert_eq!(left.size, (600, 800).into());
        assert_eq!(top, Rect::new((600, 0).into(), (600, 400).into()));
        assert_eq!(bottom, Rect::new((600, 400).into(), (600, 400).into()));
        let (a, b) = split(bottom, true, 11);
        assert_eq!(a.loc.x + a.size.w + 11, b.loc.x);
        assert_eq!(b.loc.x + b.size.w, 1200);
    }
}

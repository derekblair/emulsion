//! A picture of the sky dome that is painted only where somebody looks, and
//! only as finely as they look. A tile is a pure function of its place, so it
//! does not matter which thread happens to ask for it first.

use crate::env::{dir_to_uv, uv_to_dir};
use em_base::{par, Fx8, V3x8, V3};
use std::f32::consts::TAU;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

/// Light arriving from something in the sky, and the share of the light from
/// behind it that comes through.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Layer {
    pub light: V3,
    pub pass: f32,
}

impl Layer {
    pub const CLEAR: Layer = Layer { light: V3::ZERO, pass: 1.0 };
}

/// Cells along a tile's edge; corners are shared with the next tile.
pub const SIDE: usize = 64;
/// Cells once around the horizon at the coarsest level. Each further level
/// has twice as many; the finest resolves a pixel of a long lens.
pub(super) const ROUND: usize = 256;
pub(super) const LEVELS: usize = 9;

/// The coarsest level with no cell wider than `width` radians.
fn level(width: f32) -> usize {
    (TAU / ROUND as f32 / width.max(1e-6)).log2().ceil().clamp(0.0, LEVELS as f32 - 1.0) as usize
}

/// What a painter is asked for.
pub struct Tile {
    /// Cells around the horizon at this level.
    pub round: usize,
    /// Position of the first corner, in cells from -z at the zenith.
    pub col: usize,
    pub row: usize,
}

impl Tile {
    /// Angle between neighbouring corners.
    pub fn step(&self) -> f32 {
        TAU / self.round as f32
    }
    /// Level and tile index within `Canvas`, if this tile sits on the standard
    /// pyramid grid.
    pub fn slot(&self) -> Option<(usize, usize)> {
        if self.round < ROUND || !self.round.is_power_of_two() || self.col % SIDE != 0 || self.row % SIDE != 0 {
            return None;
        }
        let level = (self.round / ROUND).trailing_zeros() as usize;
        if level >= LEVELS {
            return None;
        }
        let across = self.round / SIDE;
        Some((level, (self.row / SIDE) * across + (self.col / SIDE)))
    }
    /// Directions of all `(SIDE + 1)^2` corners, row by row.
    pub fn directions(&self) -> Vec<V3> {
        let at = |k: usize| {
            let (x, y) = (self.col + k % (SIDE + 1), self.row + k / (SIDE + 1));
            uv_to_dir(x as f32 / self.round as f32, y as f32 * 2.0 / self.round as f32)
        };
        (0..(SIDE + 1) * (SIDE + 1)).map(at).collect()
    }
}

pub trait Paint: Send + Sync {
    fn paint(&self, tile: &Tile) -> Vec<Layer>;
    /// Light from eight directions above the horizon and the share that comes through, in
    /// the detail that `width` radians show.
    fn glance(&self, d: V3x8, width: f32) -> (V3x8, Fx8);
}

/// Levels below this are small enough to keep permanently (at most 340 tiles).
const COARSE: usize = 4;
/// Maximum tiles cached per dome before fine overflow queries fall back to
/// direct evaluation, preventing refracting glass from filling RAM.
const MAX_TILES: usize = 2048;

/// The upper half of the dome; nothing is painted below the horizon.
pub struct Canvas {
    painter: Box<dyn Paint>,
    levels: [OnceLock<Vec<OnceLock<Vec<Layer>>>>; LEVELS],
    tiles: AtomicUsize,
}

impl Canvas {
    pub fn new(painter: impl Paint + 'static) -> Canvas {
        Canvas {
            painter: Box::new(painter),
            levels: std::array::from_fn(|_| OnceLock::new()),
            tiles: AtomicUsize::new(0),
        }
    }

    fn level_tiles(&self, level: usize) -> &[OnceLock<Vec<Layer>>] {
        self.levels[level].get_or_init(|| {
            let across = (ROUND << level) / SIDE;
            (0..across * across / 4).map(|_| OnceLock::new()).collect()
        })
    }

    /// What `Paint::glance` tells, with nothing painted.
    pub fn glance(&self, d: V3x8, width: f32) -> (V3x8, Fx8) {
        self.painter.glance(d, width)
    }

    /// Tile `i` of a level, painted now if nobody has looked there before.
    fn tile(&self, level: usize, i: usize) -> &[Layer] {
        let (round, across) = (ROUND << level, (ROUND << level) / SIDE);
        self.level_tiles(level)[i].get_or_init(|| {
            self.tiles.fetch_add(1, Ordering::Relaxed);
            self.painter.paint(&Tile { round, col: i % across * SIDE, row: i / across * SIDE })
        })
    }

    /// Number of tiles painted so far across all levels.
    #[cfg(test)]
    pub fn painted(&self) -> usize {
        self.levels.iter().filter_map(|l| l.get()).flatten().filter(|t| t.get().is_some()).count()
    }

    /// Paint all that a look of `width` radians can show, whatever its direction.
    /// Who wants a tile that another thread is painting has to wait for it: threads
    /// that go over the sky side by side would paint one tile after the other.
    pub fn complete(&self, width: f32) {
        let level = level(width);
        par::for_each(self.level_tiles(level).len(), |i| {
            self.tile(level, i);
        });
    }

    /// The layer in direction `d`, resolved to `width` radians: no cell is wider
    /// than that, or the edges of clouds would be strings of beads.
    pub fn at(&self, d: V3, width: f32) -> Layer {
        if d.y <= 0.0 {
            return Layer::CLEAR;
        }
        let level = level(width);
        let round = ROUND << level;
        let (u, v) = dir_to_uv(d);
        let (x, y) = (u * round as f32, v * 0.5 * round as f32);
        let (cx, cy) = ((x as usize).min(round - 1), (y as usize).min(round / 4 - 1));
        let idx = cy / SIDE * (round / SIDE) + cx / SIDE;
        let slot = &self.level_tiles(level)[idx];
        let tile = match slot.get() {
            Some(t) => t.as_slice(),
            None if level >= COARSE && self.tiles.load(Ordering::Relaxed) >= MAX_TILES => {
                let (light, pass) = self.painter.glance(V3x8::splat(d), TAU / round as f32);
                return Layer { light: light.lane(0), pass: pass.lane(0) };
            }
            None => self.tile(level, idx),
        };
        let (fx, fy) = (x - cx as f32, y - cy as f32);
        let k = (cy % SIDE) * (SIDE + 1) + cx % SIDE;
        let (a, b, c, d) = (tile[k], tile[k + 1], tile[k + SIDE + 1], tile[k + SIDE + 2]);
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        Layer {
            light: a.light.mix(b.light, fx).mix(c.light.mix(d.light, fx), fy),
            pass: mix(mix(a.pass, b.pass, fx), mix(c.pass, d.pass, fx), fy),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::hash::Rng;

    /// Paints every corner with its own direction.
    struct Compass;
    impl Paint for Compass {
        fn paint(&self, tile: &Tile) -> Vec<Layer> {
            tile.directions().into_iter().map(|light| Layer { light, pass: 0.5 }).collect()
        }
        fn glance(&self, d: V3x8, _: f32) -> (V3x8, Fx8) {
            (d, Fx8::splat(0.5))
        }
    }

    #[test]
    fn tiles_meet_without_seams() {
        let c = Canvas::new(Compass);
        let mut r = Rng::new(3);
        for i in 0..4000 {
            let d = em_base::v3(r.range(-1.0, 1.0), r.range(0.02, 1.0), r.range(-1.0, 1.0)).norm();
            let width = [0.05, 0.01, 0.002][i % 3];
            let got = c.at(d, width);
            assert!((got.light - d).len() < width.min(TAU / ROUND as f32) && got.pass == 0.5, "{d:?} {got:?}");
        }
        assert_eq!(c.at(-V3::Y, 0.01), Layer::CLEAR);
    }

    /// Counts the tiles it paints.
    struct Counting(std::sync::Arc<std::sync::atomic::AtomicUsize>);
    impl Paint for Counting {
        fn paint(&self, tile: &Tile) -> Vec<Layer> {
            self.0.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            vec![Layer::CLEAR; tile.directions().len()]
        }
        fn glance(&self, _: V3x8, _: f32) -> (V3x8, Fx8) {
            (V3x8::zero(), Fx8::one())
        }
    }

    /// Once all of it is painted for looks of some width, such looks add nothing;
    /// and one just as wide as the coarsest cells is content with these.
    #[test]
    fn a_complete_picture_needs_no_more_paint() {
        let painted = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let c = Canvas::new(Counting(painted.clone()));
        let count = || painted.load(std::sync::atomic::Ordering::Relaxed);
        for (width, tiles) in [(TAU / ROUND as f32, 4), (0.01, 4 + 64)] {
            c.complete(width);
            assert_eq!(count(), tiles);
            let mut r = Rng::new(5);
            (0..2000).for_each(|_| {
                c.at(em_base::v3(r.range(-1.0, 1.0), r.range(0.0, 1.0), r.range(-1.0, 1.0)).norm(), width);
            });
            assert_eq!(count(), tiles);
        }
    }

    #[test]
    fn unused_levels_stay_unallocated() {
        let c = Canvas::new(Compass);
        assert!(c.levels.iter().all(|l| l.get().is_none()));
        let _ = c.glance(V3x8::splat(V3::Y), 0.1);
        assert!(c.levels.iter().all(|l| l.get().is_none()));
        let _ = c.at(V3::Y, TAU / ROUND as f32);
        assert!(c.levels[0].get().is_some() && c.levels[1..].iter().all(|l| l.get().is_none()));
    }

    /// Light on one side of a line, none on the other.
    struct Edge;
    impl Paint for Edge {
        fn paint(&self, tile: &Tile) -> Vec<Layer> {
            tile.directions().into_iter().map(|d| Layer { light: V3::splat(if d.x > 0.1 { 1.0 } else { 0.0 }), pass: 0.0 }).collect()
        }
        fn glance(&self, d: V3x8, _: f32) -> (V3x8, Fx8) {
            (V3x8::gray(d.x.gt(Fx8::splat(0.1)).select(Fx8::one(), Fx8::zero())), Fx8::zero())
        }
    }

    /// However wide one looks, an edge takes no more than that.
    #[test]
    fn edges_are_as_sharp_as_the_look() {
        let c = Canvas::new(Edge);
        for k in 0..40 {
            let width = 0.02 * 0.9f32.powi(k);
            let blurred = (0..4000).filter(|i| {
                let x = 0.1 + (*i as f32 / 2000.0 - 1.0) * 0.05;
                let light = c.at(em_base::v3(x, 0.05, -(1.0 - x * x - 0.0025f32).sqrt()), width).light.x;
                light > 0.0 && light < 1.0
            });
            let wide = blurred.count() as f32 * 0.05 / 2000.0;
            assert!(wide < 1.05 * width, "{wide} for {width}");
        }
    }

    #[test]
    fn fine_overflow_respects_tile_cap_and_matches_glance() {
        let c = Canvas::new(Compass);
        let mut r = Rng::new(11);
        for _ in 0..MAX_TILES + 1200 {
            let d = em_base::v3(r.range(-1.0, 1.0), r.range(0.05, 1.0), r.range(-1.0, 1.0)).norm();
            let got = c.at(d, 1e-4);
            assert!((got.light - d).len() < 0.01 && got.pass == 0.5, "{d:?} {got:?}");
        }
        assert!(c.painted() <= MAX_TILES, "painted {} > {MAX_TILES}", c.painted());
    }
}

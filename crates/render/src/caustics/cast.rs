//! How many beams to send where: every window starts with coarse tiles, and
//! each tile is divided until its beams land no wider apart than the light's
//! own blur, or than the picture can show.

use super::aim::Window;
use super::beam::Lot;
use super::follow::{follow, Landing};
use crate::matter::Sight;
use crate::prepare::Prepared;
use em_base::{hash, par, V3};
use em_field::Machine;
use std::ops::Range;

/// Tiles along the longer side of a window.
const TILES: (f32, f32) = (4.0, 48.0);
/// Pixels per tile where the limits above allow.
const TILE: f32 = 10.0;
/// Probe beams along each side of a tile in the coarse pass.
const PROBE: u32 = 2;
/// Most cells along the side of a tile.
const FINEST: f32 = 64.0;
/// How finely a tile may be divided. Few steps, far apart: how many beams a tile
/// gets depends on the camera and on the glass around, and every other number
/// lays a new lattice. That shows where light has been through glass so often
/// that its beams land far apart.
const STEPS: [u32; 12] = [1, 2, 3, 4, 6, 8, 12, 16, 24, 32, 48, 64];
/// Widest distance between beams relative to what blurs them.
const GAP: f32 = 0.6;
/// Beams followed together.
const BATCH: u32 = 256;

/// A window in front of a body, the light that shines through it, and how
/// finely its tiles are divided.
pub struct Cast {
    window: Window,
    light: u32,
    item: u32,
    tiles: [usize; 2],
    /// Cells along the side of each tile.
    fine: Vec<u32>,
    /// Pixels across the window.
    wide: f32,
}

impl Cast {
    /// `px` is the size of a pixel at the body, cm.
    pub fn new(window: Window, light: u32, item: u32, px: f32) -> Cast {
        let long = window.size[0].max(window.size[1]);
        let side = long / (long / (px * TILE)).clamp(TILES.0, TILES.1);
        let tiles = window.size.map(|s| (s / side).ceil().max(1.0) as usize);
        Cast { window, light, item, tiles, fine: vec![PROBE; tiles[0] * tiles[1]], wide: long / px }
    }

    pub fn wide(&self) -> f32 {
        self.wide
    }

    pub fn cells(&self) -> u64 {
        self.fine.iter().map(|&m| (m * m) as u64).sum()
    }

    /// Divide tiles by what their first beams showed. `sees` tells whether a
    /// beam lands where the camera looks (directly or through refraction), and
    /// `blur` is the smallest detail that matters there.
    pub fn refine(&mut self, landed: &[Landing], sees: impl Fn(&super::beam::Beam) -> bool, blur: impl Fn(V3, bool) -> f32) {
        let mut need = vec![(0.0f32, 0.0f32, 0.0f32); self.fine.len()];
        for Landing { beam: b, .. } in landed {
            let t = b.tile as usize;
            let in_view = sees(b);
            let g = b.gap(blur(b.o, in_view)) / GAP * self.fine[t] as f32;
            let (n, w, most) = &mut need[t];
            let power = b.power.luma();
            *n += power * g;
            *w += power;
            *most = most.max(g);
        }
        // Blend mean and peak across the tile's probes so one beam near a focus
        // cannot starve the rest of the tile.
        let need: Vec<f32> = need.iter().map(|(n, w, most)| 0.5 * (n / w.max(1e-30) + *most)).collect();
        // An edge of the pattern or of the frame may hide in a neighbouring tile.
        let [nu, nv] = self.tiles;
        for (i, m) in self.fine.iter_mut().enumerate() {
            let (x, y) = (i % nu, i / nu);
            let mut want = 1.0f32;
            for yy in y.max(1) - 1..=(y + 1).min(nv - 1) {
                for xx in x.max(1) - 1..=(x + 1).min(nu - 1) {
                    want = want.max(need[yy * nu + xx]);
                }
            }
            *m = want.ceil().min(FINEST) as u32;
        }
        self.smooth();
    }

    /// Divide every tile `k` times as finely, keeping neighbouring tiles within
    /// a factor of two so no sharp step can open a dark seam at a tile border.
    pub fn scale(&mut self, k: f32) {
        self.fine.iter_mut().for_each(|m| *m = (*m as f32 * k).round().max(1.0) as u32);
        self.smooth();
        self.fine.iter_mut().for_each(|m| *m = step(*m));
    }

    /// Step resolution down by at most half across each tile edge.
    fn smooth(&mut self) {
        let [nu, nv] = self.tiles;
        for rev in [false, true] {
            for idx in 0..nu * nv {
                let i = if rev { nu * nv - 1 - idx } else { idx };
                let (x, y) = (i % nu, i / nu);
                let mut m = self.fine[i];
                if (!rev && x > 0) || (rev && x + 1 < nu) {
                    m = m.max(self.fine[if rev { i + 1 } else { i - 1 }].div_ceil(2));
                }
                if (!rev && y > 0) || (rev && y + 1 < nv) {
                    m = m.max(self.fine[if rev { i + nu } else { i - nu }].div_ceil(2));
                }
                self.fine[i] = m;
            }
        }
    }

    /// Send the beams of some tiles.
    fn send(&self, r: &Prepared, tiles: Range<usize>, key: u32, at: [f32; 2]) -> Vec<Landing> {
        let (w, h) = (1.0 / self.tiles[0] as f32, 1.0 / self.tiles[1] as f32);
        let mut beams = vec![];
        for t in tiles {
            let m = self.fine[t];
            let (x, y, k) = ((t % self.tiles[0]) as f32, (t / self.tiles[0]) as f32, 1.0 / m as f32);
            for c in 0..m * m {
                let (i, j) = ((c % m) as f32 + at[0], (c / m) as f32 + at[1]);
                if let Some(mut b) = self.window.beam((x + i * k) * w, (y + j * k) * h, k * w, k * h) {
                    b.tile = t as u32;
                    b.key = hash::combine(hash::combine(key, t as u32), c);
                    b.lot = Lot::new((t % self.tiles[0]) as u32 * m + c % m, (t / self.tiles[0]) as u32 * m + c / m, key);
                    b.s = hash::unit(hash::combine(b.key, 0x5eed));
                    beams.push(b);
                }
            }
        }
        // Beams from the sun start at the body: from outside of a landscape a
        // drop of water could not be aimed at.
        let mut ways: Vec<Sight> = beams.iter().filter_map(|b| self.window.to_sun(b)).collect();
        r.dim(&mut Machine::default(), &mut ways.iter_mut().collect::<Vec<_>>());
        beams.iter_mut().zip(&ways).for_each(|(b, way)| b.power = b.power * way.left);
        let beams = beams.into_iter().filter(|b| b.power != V3::ZERO).map(|b| (b, b.power.luma()));
        follow(r, beams.collect(), r.lights.goal(self.light), self.item)
    }
}

/// `x` in steps of a factor of the root of two, rounded down.
pub fn coarse(x: f32) -> f32 {
    ((x.log2() * 2.0).floor() * 0.5).exp2()
}

/// The next of the `STEPS` that is no smaller than `m`.
fn step(m: u32) -> u32 {
    STEPS.into_iter().find(|s| *s >= m).unwrap_or(m)
}

/// A number for every cast, from its body and its light and not from its place in
/// the list: where one body leaves the picture, the beams of the others stay.
fn keys(casts: &[Cast], seed: u32) -> Vec<u32> {
    let mut seen = std::collections::HashMap::new();
    let number = |c: &Cast| {
        let n = seen.entry((c.item, c.light)).or_insert(0);
        *n += 1;
        [c.item, c.light, *n].into_iter().fold(seed, hash::combine)
    };
    casts.iter().map(number).collect()
}

/// Send every beam of `casts` and return where they landed, by cast. Beams run
/// through the middle of their cells so that the lattice rests from frame to
/// frame, unless a `seed` moves it.
/// `each` makes what is kept of those that were followed together.
pub fn send<T: Send>(r: &Prepared, casts: &[Cast], seed: Option<u32>, each: impl Fn(Vec<Landing>) -> Vec<T> + Sync) -> Vec<Vec<T>> {
    let mut jobs: Vec<(usize, Range<usize>)> = vec![];
    for (k, c) in casts.iter().enumerate() {
        let (mut start, mut n) = (0, 0);
        for (t, m) in c.fine.iter().enumerate() {
            n += m * m;
            if n >= BATCH || t + 1 == c.fine.len() {
                jobs.push((k, start..t + 1));
                (start, n) = (t + 1, 0);
            }
        }
    }
    let keys = keys(casts, seed.unwrap_or(0) ^ 0xca57);
    let landed = par::map(jobs.len(), |i| {
        let (k, tiles) = &jobs[i];
        let key = keys[*k];
        let at = seed.map_or([0.5; 2], |_| [1, 2].map(|i| hash::unit(hash::combine(key, i))));
        each(casts[*k].send(r, tiles.clone(), key, at))
    });
    let mut out: Vec<Vec<T>> = casts.iter().map(|_| vec![]).collect();
    jobs.iter().zip(landed).for_each(|((k, _), l)| out[*k].extend(l));
    out
}

#[cfg(test)]
mod tests {
    use super::super::aim::patches;
    use super::*;
    use em_base::Aabb;
    use em_scene::{Light, LightShape};

    /// Other glass that rolls into the picture takes a share of the beams. The
    /// lattice of glass that lies still must not follow every such change.
    #[test]
    fn a_lattice_rests_while_the_share_of_beams_changes_a_little() {
        let body = Aabb::new(V3::splat(-1.0), V3::splat(1.0)).corners();
        let sun = Light::new(LightShape::Sun { dir: V3::new(0.3, 0.8, 0.2).norm(), angle: 0.005 }, V3::splat(1.0));
        let window = Window::new(patches(&sun, V3::ZERO, 0.1)[0], &body).unwrap();
        let lattice = |k: f32| {
            let mut c = Cast::new(window.clone(), 0, 0, 0.02);
            c.fine.iter_mut().for_each(|m| *m = 22);
            c.scale(k);
            c.fine
        };
        let some: Vec<_> = (0..40).map(|i| lattice(0.5 + 0.0125 * i as f32)).collect();
        let new = some.windows(2).filter(|w| w[0] != w[1]).count();
        assert!(new <= 2, "{new} new lattices while the share of beams doubles");
        assert!(some[39][0] >= some[0][0] * 3 / 2, "and yet it grows finer with more beams");
    }

    /// A bubble in one marble leaves the picture: the beams of the others stay.
    #[test]
    fn glass_keeps_its_beams_when_other_glass_leaves() {
        let body = Aabb::new(V3::splat(-1.0), V3::splat(1.0)).corners();
        let sun = Light::new(LightShape::Sun { dir: V3::Y, angle: 0.005 }, V3::splat(1.0));
        let window = Window::new(patches(&sun, V3::ZERO, 0.1)[0], &body).unwrap();
        let some = |items: &[u32]| keys(&items.iter().map(|&i| Cast::new(window.clone(), 0, i, 0.02)).collect::<Vec<_>>(), 1);
        let (all, fewer) = (some(&[3, 5, 7, 7]), some(&[3, 7, 7]));
        assert!(all[2..] == fewer[1..] && all[0] == fewer[0]);
        assert!(all[2] != all[3], "two windows of a body differ");
    }
}

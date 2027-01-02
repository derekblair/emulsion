//! Light that reaches rough surfaces through glass and liquid or off mirrors.
//!
//! Paths from the camera find such light only by accident, so it is followed
//! from the lights instead: a lattice of beams goes from every light through
//! a window in front of every clear body, bends with it, and leaves patches
//! of light where it lands. What they add up to is kept in cells about the
//! size of a pixel, or of a square of pixels that share their paths, where rough
//! path vertices find it; the path tracer leaves out what is held there already
//! (`owns`).
//!
//! The lattice is tied to the body and the light, not to chance, so the
//! pattern is free of noise and moves as smoothly as they do.

mod aim;
mod beam;
mod cast;
mod follow;
mod splat;

pub use splat::Found;

use crate::cells::{Cell, Cells};
use crate::frame::Settings;
use crate::neighbours::SPECTRUM;
use crate::path::surface::{look_up, surface, Faces};
use crate::prepare::Prepared;
use cast::Cast;
use em_base::{hash, v3, Aabb, Fx8, V3x8, LANES, V3};
use em_field::Machine;
use em_geo::Hit;
use em_scene::{LightShape, Slot};
use em_shade::bsdf::Bsdf;
use splat::{Splat, Splats};
use std::array::from_fn;
use std::sync::OnceLock;

/// Widest patch of a light, in radians from its middle as seen from the glass.
const WIDEST: f32 = 0.15;
/// Most beams to send for one body, per pixel of the picture or square of pixels.
const BEAMS: f32 = 0.25;
/// Where there is more glass than that, all of it shares as many beams as so many
/// bodies may have.
const MANY: f32 = 2.0;
/// Most beams are right for so few paths per pixel. A picture with more shows finer
/// light, and has so many times as many beams at most: where light has been through
/// several glasses that move, too few make its pattern jump from frame to frame.
const FEW: f32 = 4.0;
const MORE: f32 = 4.0;
/// How much closer they lie, along both axes, in a reference.
const EXACT: f32 = 3.0;
/// Pixels a body must cover for its caustics to be worth following.
const SMALLEST: f32 = 2.0;
/// Patches of light this much fainter than all light around are thinned out.
const DIM: f32 = 3e-3;
/// Deviation of the blur that makes a cell stand for its surroundings, in
/// edges.
const SOFT: f32 = 0.28;
/// Blur of the patches of light where they are looked at, in pixels: that of
/// a cell and of interpolating between cells.
const BLUR: f32 = 0.35;
/// Ways of light that are kept in a cell. Light through the side of a glass and
/// through its foot may both be there, and that from a mirror. And how many
/// numbers that makes, with the share of the sun by colours.
const WAYS: usize = 6;
const AGES: usize = WAYS + 3;
/// Colours seen this many pixels apart are looked up apart.
const APART: f32 = 0.1;
/// How much coarser patches may be where the camera does not look.
const UNSEEN: f32 = 6.0;

#[derive(Default)]
pub struct Caustics {
    splats: Splats,
    cells: Cells<6>,
    /// How far the light in a cell has come: which share of it is that of the sun,
    /// which has always been there, and so many ways that stand for the rest.
    /// Filled only if somebody asks.
    ages: OnceLock<Cells<AGES>>,
    /// Pixels to the side of what light is looked at in.
    grain: f32,
    /// By light, then by item: is the light they pass on held here?
    owned: Vec<bool>,
    items: usize,
}

impl Caustics {
    /// Follow light through the clear bodies of a scene.
    pub fn new(r: &Prepared, set: &Settings) -> Caustics {
        let lights = r.lights.list();
        let items = r.scene.items.len();
        let glass: Vec<u32> = (0..items as u32).filter(|&i| bends_light(r, i)).collect();
        if glass.is_empty() || lights.is_empty() || set.caustics <= 0.0 {
            return Caustics::default();
        }
        let mut owned = vec![false; lights.len() * items];
        let mut casts = vec![];
        for &item in &glass {
            let it = &r.matter.world.items[item as usize];
            let full = [0.0, 1.0].map(|s| it.shape.bounds().corners().map(|c| it.at(s).point(c))).concat();
            let whole = it.bounds();
            let near = (whole.size().len() > 2500.0).then(|| visible_bounds(r, item, whole)).flatten();
            for (i, l) in lights.iter().enumerate() {
                let (scope, corners) = match (near, &l.shape) {
                    (Some(b), LightShape::Sun { .. }) => (b, b.corners().to_vec()),
                    _ => (whole, full.clone()),
                };
                let px = r.view.pixel(scope.center());
                let lamps = aim::patches(l, scope.center(), WIDEST);
                let windows: Vec<_> = lamps.iter().filter_map(|p| aim::Window::new(*p, &corners)).collect();
                if windows.is_empty() || windows.len() < lamps.len() {
                    continue;
                }
                owned[i * items + item as usize] = true;
                if scope.size().len() >= px * SMALLEST {
                    casts.extend(windows.into_iter().map(|w| Cast::new(w, i as u32, item, px)));
                }
            }
        }
        // A coarse pass shows where the light goes and how finely it is drawn.
        // Detail that would be lost anyway.
        let squares = set.squares();
        let grain = squares.side as f32;
        let eye = r.view.eye();
        // A floor point seen through water or glass appears lifted to where
        // Snell's law bends the view ray across the surface, which can lie
        // inside the frame even when both the floor hit and the sun entry do not.
        let sees = |b: &beam::Beam| {
            let entry = b.o - b.d * b.leg;
            if r.view.sees(b.o) || r.view.sees(entry) {
                return true;
            }
            let n = b.inside.ior(&r.matter);
            n > 1.01 && refracted_seen(r, eye, b.o, entry.y, n)
        };
        let blur = |p: V3, in_view: bool| r.view.pixel(p) * grain * BLUR * if in_view { 1.0 } else { UNSEEN };
        let first = cast::send(r, &casts, None, |some| some);
        casts.iter_mut().zip(&first).for_each(|(c, landed)| c.refine(landed, sees, blur));
        // What a body gets depends on how large it is and on how much glass there is,
        // not on what the rest of it asks for: that changes whenever some of it
        // rolls into the picture, and the light behind glass that lies still would
        // be drawn anew every time.
        let paths = set.spp as f32 / (squares.side * squares.side) as f32;
        let most = (squares.len() as f32 * BEAMS * (paths / FEW).clamp(1.0, MORE)).clamp(1e4, 2.4e6);
        let all: f32 = casts.iter().map(Cast::wide).sum();
        let fine = set.caustics * if set.exact { EXACT } else { 1.0 };
        for c in &mut casts {
            let mine = most * (MANY * c.wide() / all).min(1.0);
            c.scale(fine * cast::coarse(mine / c.cells() as f32).sqrt().min(1.0));
        }
        let landed = cast::send(r, &casts, set.exact.then_some(set.seed), |some| {
            let mut splats = vec![];
            for l in &some {
                Splat::landed(l, 0.1 * blur(l.beam.o, sees(&l.beam)), r.lights.level(l.beam.o) * DIM, &mut splats);
            }
            splats
        });
        let splats: Vec<Splat> = landed.into_iter().flatten().collect();
        let cells = if splats.is_empty() {
            Cells::default()
        } else {
            Cells::new((squares.len() * 4).min(splats.len().saturating_mul(16).max(65_536)))
        };
        Caustics { splats: Splats::new(splats), cells, ages: OnceLock::new(), grain, owned, items }
    }

    /// Light at `p`, on the surface of `item` with normal `n`, that came
    /// through glass or off a mirror, in the detail that a pixel `size` cm
    /// wide shows. Interpolated by random numbers `u`. Who looks through water or
    /// glass sees the blue light of a place that lies `hue` further along the
    /// surface than that of the red.
    #[inline(always)]
    pub fn seen(&self, item: u32, p: V3, hue: V3, n: V3, size: f32, u: [f32; 3]) -> Option<Found> {
        if hue.len2() < (APART * size).powi(2) {
            return self.at(item, p, n, size, u);
        }
        let span = hue.len();
        let mut flux = V3::ZERO;
        let mut d = V3::ZERO;
        for (aside, wide, rgb) in SPECTRUM {
            let weight = V3::new(rgb[0], rgb[1], rgb[2]);
            // Five narrow spectral bands resolve water dispersion smoothly with
            // one lookup each; only very wide dispersion splits a band in two.
            let split = span * wide > 0.65 * size;
            let (taps, share) = if split { (2, 0.5) } else { (1, 1.0) };
            for k in 0..taps {
                let off = if split { -1.0 + 2.0 * k as f32 } else { 0.0 };
                if let Some(f) = self.at(item, p + hue * (aside + wide * off), n, size, u) {
                    let v = f.flux * weight * share;
                    flux += v;
                    d += f.d * v.luma();
                }
            }
        }
        (flux.max_comp() > 0.0).then(|| Found { flux, d: d.norm() })
    }

    fn at(&self, item: u32, p: V3, n: V3, size: f32, u: [f32; 3]) -> Option<Found> {
        if self.splats.is_empty() {
            return None;
        }
        let cell = Cell::around(p, n, size * self.grain, u).of(hash::combine64(1, item as u64));
        let [r, g, b, x, y, z] = self.cells.get(cell, |c| {
            let f = self.splats.around(item, c.center(), c.edge() * SOFT);
            [f.flux.x, f.flux.y, f.flux.z, f.d.x, f.d.y, f.d.z]
        });
        let flux = V3::new(r, g, b);
        (flux.max_comp() > 0.0).then(|| Found { flux, d: V3::new(x, y, z) })
    }

    /// Which share of the light that is `seen` with the same `u` the sun has, by
    /// colours, and how far the rest has come from its lamp; by the random number
    /// `one` that is one of all ways there are.
    pub fn way(&self, item: u32, p: V3, n: V3, size: f32, u: [f32; 3], one: u32) -> (V3, f32) {
        let ages = self.ages.get_or_init(|| Cells::new(self.cells.room()));
        let cell = Cell::around(p, n, size * self.grain, u).of(hash::combine64(1, item as u64));
        let [r, g, b, some @ ..]: [f32; AGES] = ages.get(cell, |c| {
            let (sun, ways) = self.splats.ages::<WAYS>(item, c.center(), c.edge() * SOFT, hash::unit(c.key() as u32));
            from_fn(|k| if k < 3 { [sun.x, sun.y, sun.z][k] } else { ways[k - 3] })
        });
        (V3::new(r, g, b), some[one as usize % WAYS])
    }

    /// Does `at` account for light from `light` that meets `item` first on
    /// its way to a rough surface?
    #[inline(always)]
    pub fn owns(&self, light: u32, item: u32) -> bool {
        self.owned.get(light as usize * self.items + item as usize).copied().unwrap_or(false)
    }

    /// Does `at` account for any light that meets `item` first?
    #[inline(always)]
    pub fn owns_item(&self, item: u32) -> bool {
        (item as usize) < self.items && self.owned.iter().skip(item as usize).step_by(self.items).any(|&o| o)
    }
}

/// Would the camera at `eye` see `p` through a horizontal surface at height
/// `level` separating air from a medium of index `ior`?
fn refracted_seen(r: &Prepared, eye: V3, p: V3, level: f32, ior: f32) -> bool {
    let (he, hf) = (eye.y - level, level - p.y);
    if he <= 0.0 || hf <= 0.0 {
        return false;
    }
    let (dx, dz) = (p.x - eye.x, p.z - eye.z);
    let dist = dx.hypot(dz);
    if dist < 1e-4 {
        return r.view.sees(v3(p.x, level, p.z));
    }
    // Snell's law on the surface: r_e / hypot(r_e, he) = ior * r_f / hypot(r_f, hf).
    let max_rf = hf / (ior * ior - 1.0).max(1e-3).sqrt();
    let (mut lo, mut hi) = ((dist - max_rf).max(0.0), dist);
    for _ in 0..6 {
        let mid = 0.5 * (lo + hi);
        let rf = dist - mid;
        if mid / mid.hypot(he) < ior * rf / rf.hypot(hf) {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    let t = 0.5 * (lo + hi) / dist;
    r.view.sees(v3(eye.x + dx * t, level, eye.z + dz * t))
}

/// Bounds of the part of a wide clear body, such as an open sea or lake, that
/// lies within the camera's view close enough for caustics to resolve.
fn visible_bounds(r: &Prepared, item: u32, whole: Aabb) -> Option<Aabb> {
    let it = &r.matter.world.items[item as usize];
    let xf = it.at(0.0);
    let eye = r.view.eye();
    let pts = &it.shape.mesh.p;
    let step = (pts.len() / 200_000).max(1);
    let mut seen = Aabb::EMPTY;
    for &p in pts.iter().step_by(step) {
        let wp = xf.point(p);
        if r.view.sees(wp) && (wp - eye).len2() < 3500.0 * 3500.0 {
            seen.grow(wp);
        }
    }
    if seen.is_empty() {
        return None;
    }
    let pad = v3(300.0, 50.0, 300.0);
    Some(Aabb::new((seen.lo - pad).max(whole.lo), (seen.hi + pad).min(whole.hi)))
}

/// Does any part of an item act as a lens or a mirror? No light passes by way
/// of lamps or of things that rays do not meet.
fn bends_light(r: &Prepared, item: u32) -> bool {
    const TRIES: usize = 32;
    let it = &r.matter.world.items[item as usize];
    if it.apart || r.scene.items[item as usize].light.is_some() {
        return false;
    }
    let n = it.shape.mesh.tri.len();
    let may = |m: u32| {
        let m = &r.matter.materials[m as usize];
        !m.thin && (m.drives(Slot::Clear) || m.drives(Slot::Metal))
    };
    let mut hits: Vec<(u32, Hit)> = (0..TRIES.min(n))
        .map(|k| Hit { t: 0.0, u: 0.3, v: 0.3, tri: (k * n / TRIES.min(n)) as u32, item, ..Hit::MISS })
        .map(|h| (r.matter.material_at(&h), h))
        .filter(|(m, _)| may(*m))
        .collect();
    hits.sort_by_key(|h| h.0);
    let mut machine = Machine::default();
    hits.chunk_by(|a, b| a.0 == b.0).any(|same| {
        let m = &r.matter.materials[same[0].0 as usize];
        let seen = |part: &[(u32, Hit)]| {
            let hits = from_fn(|l| &part[l.min(part.len() - 1)].1);
            Faces::new(&r.matter, hits, V3x8::splat(V3::Y), Fx8::zero(), Fx8::zero())
        };
        let mut faces: Vec<Faces> = same.chunks(LANES).map(seen).collect();
        let slots = look_up(&r.matter, &mut machine, m, &mut faces);
        faces.iter().enumerate().any(|(g, f)| {
            Bsdf::new(&surface(m, &slots, g), f.n, V3x8::zero(), f.n, Fx8::splat(m.ior)).is_pure_mirror().any()
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_caustics_keep_minimal_cells() {
        let c = Caustics::default();
        assert_eq!(c.cells.room(), 1);
        let scene = em_scene::Scene::default();
        let mut cache = crate::ShotCache::default();
        let set = Settings { w: 64, h: 36, ..Settings::default() };
        let r = Prepared::new(&scene, &mut cache, &set);
        assert_eq!(r.caustics.cells.room(), 1);
        assert_eq!(r.glow.cells_room(), 1);
    }
}

//! Lamps seen by way of drops, glass and other mirrors and lenses.
//!
//! A drop shows everything around it within a few pixels, and a lamp in it is
//! a spark far smaller than one: paths strike it by chance, hardly ever. But
//! a pixel is made of many rays, and they part where the drop bends them. One
//! path knows how its neighbours run, so it knows how likely one of them is
//! to end on the lamp, and asks for it in their place. Both ways of finding
//! light share what they find: small lamps are left to asking, wide ones,
//! whose edges should stay sharp, to paths that end there.

use super::surface::Faces;
use super::{Chain, Paths, Shift, Tracer, LANES};
use crate::bodies::{Crossing, Inside};
use crate::frame::Settings;
use crate::neighbours::{Bend, Curve, Hues, Neighbours, PEAK, REACH};
use em_base::{Fx8, Mx8, V3x8, V3};
use em_scene::Camera;
use em_shade::Bsdf;
use std::array::from_fn;

/// Standard deviations of what rays of a pixel start from: places in it, in
/// half pixels, and in the pupil, in radii of that.
const FILM: f32 = 0.82;
const PUPIL: f32 = 0.5;
/// Density per steradian of neighbours so close together that lamps are left
/// to paths.
const CLOSE: f32 = 2e4;
/// How far those that a path speaks for may part from it along any axis:
/// standard deviation of their directions, as a multiple of `again`. A rim or a
/// wire sends its neighbours all around, but first order knows no way around: it
/// has them go farther than any direction lies, and their light would be lost.
const APART: f32 = 0.8;
/// How far away others tell how a surface goes on, squared, over the squared
/// size of the patch that a pixel sees of it.
const ASKED: f32 = 4.0;

/// Share of a pixel's spread that is taken for that of the neighbours. Paths
/// vary in all of it already, so whatever is asked for gets blurred once more
/// by this much: lamps look wider than they are, and where ripples show them
/// as glints some of their light goes where nobody looks. Shrinks with more
/// samples, so the picture still converges to the exact one.
fn again(set: &Settings) -> f32 {
    if set.exact {
        0.3
    } else {
        0.95 * (set.spp as f32).cbrt().recip().max(0.2)
    }
}

/// Density of a direction that nobody else could have found.
pub(super) const SURE: f32 = 1e18;

/// Whether the neighbours of a path are known where it last set out.
#[derive(Copy, Clone, PartialEq)]
pub(super) enum Beside {
    /// It is still on its way from the lens.
    Lens,
    /// As `Paths::neighbours` has them, bent only by flat mirrors or panes.
    Known,
    /// As `Paths::neighbours` has them, after a curved mirror or lens.
    Curved,
    Unknown,
}

impl Beside {
    #[inline(always)]
    pub(super) fn is_bent(self) -> bool {
        matches!(self, Beside::Known | Beside::Curved)
    }
}

/// What eight paths see by way of a mirror or a clear surface.
pub(super) struct Cone {
    /// Lanes that ask for lamps, on the side where there is nothing but air:
    /// that of the reflection if `back` is set.
    pub lanes: Mx8,
    back: Mx8,
    /// Share of the light from there that the surface sends on.
    share: V3x8,
    /// The path on that side, two directions across it, and how dense its
    /// neighbours are around it, per steradian.
    d: V3x8,
    across: (V3x8, V3x8),
    pub density: Fx8,
    /// One over the largest variance along an axis that is used.
    least: f32,
    /// Lanes whose neighbours are known, whether the surface they met is
    /// curved, and those after the surface: sent back and let across.
    known: Mx8,
    curved: Mx8,
    after: [Neighbours<V3x8>; 2],
    hues: [Hues<V3x8>; 2],
}

/// Lane by lane one or the other.
fn select<const N: usize>(m: Mx8, a: &Neighbours<V3x8, N>, b: &Neighbours<V3x8, N>) -> Neighbours<V3x8, N> {
    let pick = |a: &[V3x8; N], b: &[V3x8; N]| from_fn(|k| V3x8::select(m, a[k], b[k]));
    Neighbours { dp: pick(&a.dp, &b.dp), dd: pick(&a.dd, &b.dd) }
}

/// Those of the paths `idx`, or what is kept of them.
fn kept<const N: usize>(all: &Neighbours<Vec<V3>, N>, idx: &[u32; LANES]) -> Neighbours<V3x8, N> {
    let of = |v: &[Vec<V3>; N]| from_fn(|k| V3x8::load_at(&v[k], idx));
    Neighbours { dp: of(&all.dp), dd: of(&all.dd) }
}
fn keep<const N: usize>(all: &mut Neighbours<Vec<V3>, N>, idx: &[u32; LANES], lanes: Mx8, on: &Neighbours<V3x8, N>) {
    for k in 0..N {
        on.dp[k].store_at(&mut all.dp[k], idx, lanes);
        on.dd[k].store_at(&mut all.dd[k], idx, lanes);
    }
}

impl Cone {
    /// Density of the direction of paths that go on, across the surface where
    /// `crossed` is set, to weigh against that of asking.
    pub fn going(&self, crossed: Mx8) -> Fx8 {
        (self.lanes & (self.back ^ crossed)).select(self.density, Fx8::splat(SURE))
    }

    /// The paths `idx` that are set in `lanes` go on, across the surface where
    /// `crossed` is set.
    pub fn store(&self, p: &mut Paths, idx: &[u32; LANES], lanes: Mx8, crossed: Mx8) {
        let lanes = lanes & self.known;
        keep(&mut p.neighbours, idx, lanes, &select(crossed, &self.after[1], &self.after[0]));
        keep(&mut p.hues, idx, lanes, &select(crossed, &self.hues[1], &self.hues[0]));
        lanes.each().for_each(|l| {
            let i = idx[l] as usize;
            if p.beside[i] != Beside::Curved {
                p.beside[i] = if self.curved.has(l) { Beside::Curved } else { Beside::Known };
            }
        });
    }

    /// How the neighbours lie around the path, as seen from `dist` away: the
    /// inverse of the covariance of their directions, and how dense they are in
    /// the middle, per steradian.
    fn spread(&self, dist: Fx8) -> ([Fx8; 3], Fx8) {
        let near = dist.recip();
        let [back, across] = &self.after;
        let [mut xx, mut xy, mut yy] = [Fx8::splat(1e-12), Fx8::zero(), Fx8::splat(1e-12)];
        for k in 0..4 {
            let v = V3x8::select(self.back, back.dd[k] + back.dp[k] * near, across.dd[k] + across.dp[k] * near);
            let (x, y) = (v.dot(self.across.0), v.dot(self.across.1));
            (xx, xy, yy) = (xx + x * x, xy + x * y, yy + y * y);
        }
        let det = (xx * yy - xy * xy).max(xx * yy * 1e-4);
        let (per, least) = (det.recip(), self.least);
        let both = (Fx8::one() + (xx + yy) * least) * per + least * least;
        ([yy * per + least, -(xy * per), xx * per + least], both.sqrt() * PEAK)
    }

    /// Where the lens shows what lies `dist` away on that side in direction `d`.
    pub fn shift(&self, d: V3x8, dist: Fx8, set: &Settings) -> [Shift; LANES] {
        let near = dist.recip();
        let [back, across] = &self.after;
        shifts(self.across, set, d, |k| V3x8::select(self.back, back.dd[k] + back.dp[k] * near, across.dd[k] + across.dp[k] * near))
    }

    /// How many neighbours per steradian see what lies `dist` away in
    /// direction `d`, times what the surface sends on of it.
    pub fn eval(&self, d: V3x8, dist: Fx8) -> V3x8 {
        let ([xx, xy, yy], density) = self.spread(dist);
        let (x, y, cos) = (d.dot(self.across.0), d.dot(self.across.1), d.dot(self.d));
        let e = x * x * xx + x * y * xy * 2.0 + y * y * yy;
        let there = cos.gt(Fx8::zero()) & e.lt(Fx8::splat(REACH));
        self.share * there.select((Fx8::one() - e / REACH).sq() * density * cos, Fx8::zero())
    }
}

/// Where the lens shows what lies in the directions `d`, if paths have come by
/// at right angles to `a` and `b`, and their neighbours go to the side by these
/// angles. Steps on the film make up for what a path has missed, and for steps
/// across the pupil.
fn shifts((a, b): (V3x8, V3x8), set: &Settings, d: V3x8, side: impl Fn(usize) -> V3x8) -> [Shift; LANES] {
    let along = |v: V3x8| (v.dot(a), v.dot(b));
    let [f0, f1, p0, p1] = from_fn(|k| along(side(k)));
    let det = f0.0 * f1.1 - f1.0 * f0.1;
    let step = |to: (Fx8, Fx8), unit: f32| {
        let per = det.recip() * (unit * FILM / set.w as f32);
        [(f1.1 * to.0 - f1.0 * to.1) * per, (f0.0 * to.1 - f0.1 * to.0) * per].map(|v| v.to_array())
    };
    let (off, x, y) = (step(along(d), again(set)), step(p0, -1.0 / PUPIL), step(p1, -1.0 / PUPIL));
    from_fn(|l| Shift { off: [off[0][l], off[1][l]], by: [x[0][l], x[1][l], y[0][l], y[1][l]] })
}

/// The neighbours of rays from the camera, which start on the pupil in
/// direction `d` at the shutter times `s`.
fn from_lens(cam: &Camera, set: &Settings, d: V3x8, s: Fx8) -> Neighbours<V3x8> {
    let m = &cam.xf[0];
    let [right, up, back] = [m.x, m.y, m.z].map(V3x8::splat);
    let across = |v: V3x8| v - d * v.dot(d);
    let (x, y, cos) = (across(right), across(up), -d.dot(back));
    let again = again(set);
    let film = cos * (again * FILM * cam.half_pixel(set.w));
    let (rx, ry) = if cam.panorama { (0.0, 0.0) } else { cam.pupil_axes() };
    let (rx, ry) = (again * PUPIL * rx, again * PUPIL * ry);
    // All that start on the pupil meet again where the picture is sharp.
    let sharp = s.mix(Fx8::splat(cam.focus[0]), Fx8::splat(cam.focus[1])) / cos.max(Fx8::splat(0.1));
    Neighbours {
        dp: [V3x8::zero(), V3x8::zero(), right * rx, up * ry],
        dd: [x * film, y * film, x * (Fx8::splat(-rx) / sharp), y * (Fx8::splat(-ry) / sharp)],
    }
}

impl Tracer<'_> {
    /// Neighbours of the paths `idx` where these have come to the points `at`,
    /// as far as they are known.
    fn neighbours(&self, p: &Paths, idx: &[u32; LANES], at: V3x8) -> Neighbours<V3x8> {
        let fresh = Mx8::from_bits((0..LANES).fold(0, |m, l| m | ((p.beside[idx[l] as usize] == Beside::Lens) as u32) << l));
        let mut near = if fresh.all() {
            from_lens(&self.r.scene.camera, self.set, V3x8::load_at(&p.d, idx), Fx8::load_at(&p.s, idx))
        } else {
            let near = kept(&p.neighbours, idx);
            if fresh.any() {
                let lens = from_lens(&self.r.scene.camera, self.set, V3x8::load_at(&p.d, idx), Fx8::load_at(&p.s, idx));
                select(fresh, &lens, &near)
            } else {
                near
            }
        };
        near.pass((at - V3x8::load_at(&p.from, idx)).len());
        near
    }

    /// How much further along a surface with normal `ng` than its red light the
    /// blue light of the paths `idx` comes from, which have met it at the points
    /// `at`.
    pub(super) fn hue(&self, p: &Paths, idx: &[u32; LANES], at: V3x8, ng: V3x8) -> V3x8 {
        // Primary rays have zero chromatic spread (`Beside::Lens`) and unknown paths return zero.
        let bent = Mx8::from_bits((0..LANES).fold(0, |m, l| m | (p.beside[idx[l] as usize].is_bent() as u32) << l));
        if !bent.any() {
            return V3x8::zero();
        }
        let hues = self.parted(p, idx, at, ng);
        V3x8::select(bent, hues.dp[0], V3x8::zero())
    }

    fn parted(&self, p: &Paths, idx: &[u32; LANES], at: V3x8, ng: V3x8) -> Hues<V3x8> {
        let (mut hues, d) = (kept(&p.hues, idx), V3x8::load_at(&p.d, idx));
        hues.pass((at - V3x8::load_at(&p.from, idx)).len());
        hues.land(d, ng, (-d.dot(ng)).max(Fx8::splat(0.02)).recip());
        hues
    }

    /// Where the lens shows what the paths `idx` come upon in their directions
    /// `d`; `near` is one over how far that is from where they last set out.
    pub(super) fn shift(&self, p: &Paths, idx: &[u32; LANES], d: V3x8, near: Fx8) -> [Shift; LANES] {
        let n = self.neighbours(p, idx, V3x8::load_at(&p.from, idx));
        shifts(d.basis(), self.set, d, |k| n.dd[k] + n.dp[k] * near)
    }

    /// Sides of the area that a pixel sees of the surfaces `f`, as steps along
    /// them. None where neighbours are not known.
    pub(super) fn pixel(&self, p: &Paths, idx: &[u32; LANES], f: &Faces) -> [V3x8; 2] {
        let known = self.known(p, idx);
        if !known.any() {
            return [V3x8::zero(); 2];
        }
        let mut near = self.neighbours(p, idx, f.at.p);
        let d = V3x8::load_at(&p.d, idx);
        near.land(d, f.ng, (-d.dot(f.ng)).max(Fx8::splat(0.02)).recip());
        let per = known.select(Fx8::splat(2.0 / (again(self.set) * FILM)), Fx8::zero());
        [near.dp[0] * per, near.dp[1] * per]
    }

    /// Lanes whose neighbours are known.
    pub(super) fn known(&self, p: &Paths, idx: &[u32; LANES]) -> Mx8 {
        Mx8::from_bits((0..LANES).fold(0, |m, l| m | ((p.beside[idx[l] as usize] != Beside::Unknown) as u32) << l))
    }

    /// Radius of the patch that pixels see around the points `at`, where the
    /// paths `idx` have come from the lens, because of its blur; and what it
    /// would be if all were sharp. No blur where neighbours are not known.
    pub(super) fn patch(&self, p: &Paths, idx: &[u32; LANES], at: V3x8) -> (Fx8, Fx8) {
        let near = self.neighbours(p, idx, at);
        let size = |k: usize, part: f32| (near.dp[k].len2() * near.dp[k + 1].len2()).sqrt().sqrt() * (1.0 / (again(self.set) * part));
        (self.known(p, idx).select(size(2, PUPIL), Fx8::zero()), size(0, FILM))
    }

    /// What the paths `idx` see by way of `f`, a perfect mirror in `lanes`.
    pub(super) fn cone(&self, p: &Paths, idx: &[u32; LANES], f: &Faces, over: &Crossing, bsdf: &Bsdf, lanes: Mx8, thin: bool) -> Option<Cone> {
        let is = |f: &dyn Fn(usize) -> bool| Mx8::from_bits((0..LANES).fold(0, |m, l| m | (f(l) as u32) << l));
        let beside = |l: usize| p.beside[idx[l] as usize];
        let known = lanes & is(&|l| p.chain[idx[l] as usize] == Chain::Seen && beside(l) != Beside::Unknown);
        if !known.any() {
            return None;
        }
        let d_in = V3x8::load_at(&p.d, idx);
        let mut near = self.neighbours(p, idx, f.at.p);
        let inv_cos = (-d_in.dot(f.ng)).max(Fx8::splat(0.02)).recip();
        near.land(d_in, f.ng, inv_cos);
        let has_hue = is(&|l| beside(l).is_bent());
        let hues = if has_hue.any() {
            let mut h = kept(&p.hues, idx);
            h.pass((f.at.p - V3x8::load_at(&p.from, idx)).len());
            h.land(d_in, f.ng, inv_cos);
            h
        } else { Hues { dp: [V3x8::zero()], dd: [V3x8::zero()] } };

        let (n, one, zero) = (bsdf.normal(), Fx8::one(), Fx8::zero());
        let (ways, slopes) = f.at.turns();
        let curved = slopes[0].len2().gt(Fx8::splat(1e-12)) | slopes[1].len2().gt(Fx8::splat(1e-12));
        let c = Curve { n, ways, slopes: slopes.map(|v| v * f.outside.select(one, -one)) };
        let c = if slopes[0].len2().gt(zero).any() || slopes[1].len2().gt(zero).any() {
            let patch = near.dp.iter().fold(zero, |sum, p| sum + p.len2()) * again(self.set).powi(-2);
            c.trusted(f.at.p, Fx8::from_array(f.item.map(|i| i as f32)), patch * ASKED)
        } else { c };
        let (eta, cos) = (over.eta.recip(), d_in.dot(n));
        let deep = one - eta.sq() * (one - cos.sq());
        let bends = [Bend::mirror(cos), Bend::lens(eta, cos, -deep.max(Fx8::splat(1e-6)).sqrt())];
        let back = is(&|l| p.inside[idx[l] as usize] == Inside::AIR);
        let ahead = is(&|l| over.far[l] == Inside::AIR) & deep.gt(zero) & Mx8::splat(!thin);
        let d = V3x8::select(back, bends[0].apply(d_in, n), bends[1].apply(d_in, n));
        let (sent, across_share) = bsdf.as_surface().map_or((V3x8::zero(), V3x8::zero()), |b| b.mirror_shares());
        let transmits = across_share.max_comp().gt(zero).any() || !back.all() || !over.eta.eq(one).all();
        let r_after = near.turn(d_in, &c, &bends[0]);
        let r_hues = hues.part(d_in, &c, &bends[0], over.parts);
        let after = [r_after, if transmits { near.turn(d_in, &c, &bends[1]) } else { r_after }];
        let hues_out = [r_hues, if transmits { hues.part(d_in, &c, &bends[1], over.parts) } else { r_hues }];
        let mut cone = Cone {
            lanes: known & (back | ahead), back, share: V3x8::select(back, sent, across_share),
            d, across: d.basis(), density: one, least: (APART * again(self.set)).powi(-2), known, curved, after, hues: hues_out,
        };
        if cone.lanes.any() {
            cone.density = cone.spread(Fx8::splat(f32::INFINITY)).1;
            cone.lanes = cone.lanes & cone.density.lt(Fx8::splat(CLOSE));
        }
        Some(cone)
    }
}

//! The sun in smooth surfaces: on ripples, metal and varnish.
//!
//! Its image there is small and very bright. Where paths have to come upon it
//! by chance, few do, and these few look like the sparks that a filter takes
//! out. But whoever looks at a surface can tell what it sends on of the sun:
//! so every sample works that out, those that merely have a look too, and the
//! picture keeps it as a kind of light of its own (`Part::Shine`).
//!
//! Relief breaks the image into glints that are smaller than a pixel. So a
//! sample does not stand for a point but for an area, and sees how far the
//! normal changes across it.

use super::cone::Beside;
use super::late::ALWAYS;
use super::scatter::{Arrival, Packet};
use super::shadow::ShadowRay;
use super::surface::{look_up, shines, surface, Faces, Slots, SMOOTH};
use super::{dim, Errand, Paths, Tracer};
use crate::frame::{Part, PARTS};
use crate::matter::Sight;
use crate::media::offsets;
use em_base::hash::combine;
use em_base::{Fx8, Mx8, V3x8, V3};
use em_scene::{Material, Slot};
use std::f32::consts::PI;

/// Side of the area that a sample stands for, in pixels: they are not spread so
/// evenly that a larger one would have no overlap.
const SIDE: f32 = 0.7;
/// Least cosine between a normal and the one that would send the sun to the
/// viewer. No relief within a pixel makes up for more.
const LEAN: f32 = 0.8;
/// An image of the sun that is fainter than this share of a white wall beside
/// it need not cost every sample a ray.
const FAINT: f32 = 0.01;

impl Tracer<'_> {
    /// Direction and size of the sun, if this errand is about how it shines.
    fn shining(&self) -> Option<(V3, f32)> {
        let shown = matches!(self.errand, Errand::Picture | Errand::Glance) && !self.set.exact;
        self.r.lights.sun_disc().filter(|_| shown)
    }

    /// Find out how far the normals of `faces` change across what a sample
    /// stands for, where the sun may shine in them.
    pub(super) fn tilt(&mut self, p: &Paths, m: &Material, arrivals: &[Arrival], slots: &Slots, faces: &mut [Faces]) {
        let Some((sun, _)) = self.shining() else { return };
        let (sun, zero) = (V3x8::splat(sun), Fx8::zero());
        let smooth = |rough: Fx8| rough.sq().lt(Fx8::splat(SMOOTH));
        let may = |(g, (f, a)): (usize, (&Faces, &Arrival))| {
            let s = surface(m, slots, g);
            let turned = (sun - V3x8::load_at(&p.d, &a.idx)).norm().dot(f.n).gt(Fx8::splat(LEAN));
            a.active & p.unmet(&a.idx) & p.straight(&a.idx) & turned & f.ng.dot(sun).gt(zero) & (smooth(s.rough) | s.coat.gt(zero) & smooth(s.coat_rough))
        };
        if !faces.iter().zip(arrivals).enumerate().any(|all| may(all).any()) {
            return;
        }
        // Only packets with smooth active lanes straight from the lens use tilt.
        let active: Vec<usize> = faces.iter().zip(arrivals).enumerate().filter_map(|(g, (_, a))| {
            let s = surface(m, slots, g);
            let gloss = a.active & p.straight(&a.idx) & (smooth(s.rough) | s.coat.gt(zero) & smooth(s.coat_rough));
            gloss.any().then_some(g)
        }).collect();
        if active.is_empty() {
            return;
        }
        let sides: Vec<[V3x8; 2]> = active.iter().map(|&g| self.pixel(p, &arrivals[g].idx, &faces[g])).collect();
        // Scale the area a sample stands for gently by sample density so
        // multi-sample frames stay sharp on pinpoint glints without leaving gaps
        // between samples along thin curved reflections.
        let has_relief = m.drives(Slot::ReliefX);
        let analytic_ripples = m.ripples.is_some() && !has_relief;
        let sample_side = if m.ripples.is_some() {
            (SIDE / (self.set.spp.max(1) as f32).powf(0.18)).clamp(0.42, SIDE)
        } else {
            SIDE
        };
        for k in 0..2 {
            if analytic_ripples {
                for (&g, side) in active.iter().zip(&sides) {
                    faces[g].tilt[k] = faces[g].turning(side[k] * sample_side);
                }
                continue;
            }
            let mut there: Vec<Faces> = active.iter().zip(&sides).map(|(&g, side)| faces[g].moved(side[k] * sample_side)).collect();
            if has_relief {
                look_up(&self.r.matter, &mut self.machine, m, &mut there);
            }
            for (&g, there) in active.iter().zip(there) {
                faces[g].tilt[k] = there.n - faces[g].n;
            }
        }
    }

    /// Request shadow rays to the sun for its image in the surfaces that `lanes`
    /// see, and leave it out of all other light that these send on.
    pub(super) fn shine(&mut self, p: &Paths, k: &mut Packet, lanes: Mx8) {
        let Some((dir, size)) = self.shining() else { return };
        let curved = (k.tilt()[0].len2() + k.tilt()[1].len2()).gt(Fx8::splat(1e-8));
        // Rippling clear water reflects the sun as glints across each pixel;
        // flat panes keep their sharp mirror disc.
        let clear = k.is_clear_surface() & curved;
        k.shines = lanes & (shines(k.m, &k.bsdf) | clear & !k.bsdf.is_rough(SMOOTH));
        let may = k.shines & self.r.lights.sun_may_reach(k.at);
        if !may.any() {
            return;
        }
        // A shadow ray goes to some point of the disc, all of which shines.
        let looks = self.r.lights.at(k.at, &k.facing).at_sun(k.q.get2(k.base + dim::SPOT));
        let Some(surf) = k.bsdf.as_surface() else { return };
        let image = if k.has_ripples() {
            surf.glint_water(V3x8::splat(dir), size, k.tilt())
        } else {
            surf.glint(V3x8::splat(dir), size, k.tilt())
        };
        let sure = (image.luma() * (PI / FAINT)).min(Fx8::one());
        let asks = may & looks.pdf.gt(Fx8::zero()) & k.q.get1(k.base + dim::LOOK).lt(sure);
        if !asks.any() {
            return;
        }
        let light = (k.beta * image * looks.radiance / (looks.pdf * sure).max(Fx8::splat(1e-30))).to_lanes();
        let o = k.at + k.outward * offsets(k.at).copysign(looks.d.dot(k.outward));
        let (o, d, dist) = (o.to_lanes(), looks.d.to_lanes(), looks.dist.to_array());
        // In a smooth surface it stands still where that does.
        let bright = |l: usize| p.beside[k.idx[l] as usize] != Beside::Unknown && p.is_bright(k.idx[l] as usize, light[l]);
        let way = (k.at - V3x8::load_at(&p.from, &k.idx)).len();
        let shift = asks.each().any(bright).then(|| self.shift(p, &k.idx, V3x8::load_at(&p.d, &k.idx), way.recip()));
        for l in asks.each() {
            let i = k.idx[l] as usize;
            let sight = Sight::to_light(o[l], d[l], dist[l], looks.goal(l), p.s[i], combine(p.seed[i], p.index[i]));
            let mut parts = [V3::ZERO; PARTS];
            parts[Part::Shine as usize] = light[l];
            let shift = shift.filter(|_| bright(l)).map(|s| s[l]);
            self.shadows.push(ShadowRay { sight, path: k.idx[l], light: parts, way: ALWAYS, edge: false, shift });
        }
    }
}

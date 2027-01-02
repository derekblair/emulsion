//! Follows beams from a light through clear bodies and off mirrors to the
//! first rough surface they meet.
//!
//! At every interface both ways are taken, so the light behind a glass has no
//! noise from chance reflections; branches that have become faint are thinned
//! out and the survivors widened to stand in for the rest.

use super::beam::Beam;
use crate::bodies::{Crossing, Inside};
use crate::matter::{Goal, Matter};
use crate::media::{self, offset};
use crate::neighbours::Curve;
use crate::path::surface::{look_up, surface, Faces};
use crate::path::GROUP;
use crate::prepare::Prepared;
use em_base::hash::combine;
use em_base::{Fx8, Mx8, V3x8, LANES, V3};
use em_field::Machine;
use em_geo::{Hit, Ray};
use em_scene::{Material, Slot};
use em_shade::bsdf::Bsdf;
use std::array::from_fn;

/// Interfaces a beam may cross before it is given up.
const DEPTH: u32 = 24;
/// Branches with less than this share of the light they started with are
/// thinned out.
const FAINT: f32 = 0.04;
/// Beams looked up together: each needs its point and two neighbours.
const PART: usize = GROUP / 4;

/// A beam on the rough surface it ends on.
pub struct Landing {
    pub beam: Beam,
    /// Geometric normal, on the side the light comes from.
    pub n: V3,
    pub item: u32,
}

/// Follow `beams`, each with the light it started with, away from the lamp
/// `from`. Only those count that meet `first` before anything else.
pub fn follow(r: &Prepared, beams: Vec<(Beam, f32)>, from: Goal, first: u32) -> Vec<Landing> {
    let mut f = Follower { r, first, machine: Machine::default(), next: vec![], landed: vec![] };
    let mut live = beams;
    let mut order: Vec<(u32, u32)> = vec![];
    for _ in 0..DEPTH {
        let hits: Vec<Hit> = live
            .iter()
            .map(|(b, _)| r.matter.world.hit(Ray { o: b.o, d: b.d, tmin: 0.0, tmax: f32::INFINITY }, b.s))
            .collect();
        order.clear();
        for (i, h) in hits.iter().enumerate().filter(|(_, h)| h.item != Hit::NONE) {
            let item = &r.scene.items[h.item as usize];
            let (b, _) = &mut live[i];
            b.power = b.power * between(r, b, h.t);
            b.slows = b.inside.slows(&r.matter);
            if item.no_shadow || r.matter.is_goal(h.item, from) {
                step_over(b, h.t);
                f.next.push(live[i]);
            } else if item.light.is_none() && (b.bends > 0 || h.item == first || f.is_sheet(h)) {
                order.push((r.matter.material_at(h), i as u32));
            }
        }
        order.sort_unstable();
        for same in order.chunk_by(|a, b| a.0 == b.0) {
            for part in same.chunks(PART) {
                f.meet(&r.matter.materials[part[0].0 as usize], part, &live, &hits);
            }
        }
        live = std::mem::take(&mut f.next);
        if live.is_empty() {
            break;
        }
    }
    f.landed
}

/// Share of light left after `t` in whatever fills the space.
fn between(r: &Prepared, b: &Beam, t: f32) -> V3 {
    match b.inside.owner(&r.matter).and_then(|m| m.interior) {
        Some(m) => (m.absorb + m.scatter).map(|e| (-e * t).exp()),
        None => r.haze(false).map_or(V3::ONE, |h| media::through_haze(h, b.o, b.d, t)),
    }
}

/// Carry on past a hit at distance `t` as if nothing were there.
fn step_over(b: &mut Beam, t: f32) {
    b.pass(t);
    b.o += b.d * offset(b.o);
}

struct Follower<'a> {
    r: &'a Prepared<'a>,
    first: u32,
    machine: Machine,
    next: Vec<(Beam, f32)>,
    landed: Vec<Landing>,
}

/// How a surface treats a beam that has arrived on it.
struct Interface {
    item: u32,
    /// Geometric normal, facing the beam.
    ng: V3,
    curve: Curve<V3>,
    /// Far index of refraction over near, the part of itself by which it is
    /// greater for blue light, and what the beam is inside of once it has crossed.
    eta: f32,
    parts: f32,
    far: Inside,
    /// The part that is not cut out.
    solid: f32,
    /// Acts as a mirror or a window, which sends these shares of the light
    /// back and across.
    mirror: bool,
    back: V3,
    across: V3,
}

impl Follower<'_> {
    /// Can light pass straight through where `h` is?
    fn is_sheet(&self, h: &Hit) -> bool {
        self.r.matter.materials[self.r.matter.material_at(h) as usize].lets_light_by()
    }

    /// Beams `part` arrive on surfaces of `m`.
    fn meet(&mut self, m: &Material, part: &[(u32, u32)], live: &[(Beam, f32)], hits: &[Hit]) {
        let matter = &self.r.matter;
        let (mut faces, mut groups) = (vec![], vec![]);
        for part in part.chunks(LANES) {
            let at = |l: usize| part[l.min(part.len() - 1)].1 as usize;
            let mut beams = from_fn(|l| live[at(l)]);
            let hit = from_fn(|l| &hits[at(l)]);
            let f = seen(matter, hit, &beams);
            let over = Crossing::new(matter, m, f.item, f.outside, beams.map(|b| b.0.inside));
            let there = Mx8::first(part.len()) & over.real;
            for l in 0..part.len() {
                let b = &mut beams[l].0;
                if there.has(l) {
                    b.arrive(hit[l].t, f.at.p.lane(l), f.ng.lane(l));
                } else {
                    b.inside = over.far[l];
                    step_over(b, hit[l].t);
                    self.next.push(beams[l]);
                }
            }
            let near = beside(matter, hit, &beams, &f);
            faces.push(f);
            faces.extend(near);
            groups.push((beams, there, over));
        }
        let slots = look_up(matter, &mut self.machine, m, &mut faces);
        for (g, (near, (beams, there, over))) in faces.chunks(3).zip(groups).enumerate() {
            let f = &near[0];
            let wo = -V3x8::from_lanes(|l| beams[l].0.d);
            let bsdf = Bsdf::new(&surface(m, &slots, g * 3), f.n, f.at.t, wo, over.eta);
            let (back, across) = bsdf.mirror_shares();
            let (mirror, solid) = (bsdf.is_pure_mirror(), slots[Slot::Opacity as usize][g * 3]);
            let curves = curves(near);
            for l in there.each() {
                let (b, full) = beams[l];
                let at = Interface {
                    item: f.item[l],
                    ng: f.ng.lane(l),
                    curve: curves[l],
                    eta: over.eta.lane(l),
                    parts: over.parts.lane(l),
                    far: over.far[l],
                    solid: solid.lane(l),
                    mirror: mirror.has(l),
                    back: back.lane(l),
                    across: across.lane(l),
                };
                self.split(b, full, m.thin, &at);
            }
        }
    }

    /// One beam goes its separate ways.
    fn split(&mut self, b: Beam, full: f32, thin: bool, at: &Interface) {
        if at.solid < 1.0 {
            // Cut-outs let the rest of the light by.
            let mut b = Beam { power: b.power * (1.0 - at.solid), ..b };
            b.o += b.d * offset(b.o);
            self.keep(b, full, 0);
        }
        let b = Beam { power: b.power * at.solid, ..b };
        if thin && at.mirror {
            let mut b = Beam { power: b.power * at.across, ..b };
            b.o += b.d * offset(b.o);
            return self.keep(b, full, 1);
        }
        // A sheet in front of the body this light is meant for, but not one
        // that lets light by here.
        if b.bends == 0 && at.item != self.first {
            return;
        }
        if !at.mirror {
            if b.bends > 0 {
                // Radiance rises with the square of the index of refraction.
                // Paths leave that out, as it falls again on the way back to
                // the camera; so it has to be missing here as well.
                let n = b.inside.ior(&self.r.matter);
                let beam = Beam { power: b.power / (n * n), ..b };
                self.landed.push(Landing { beam, n: at.ng, item: at.item });
            }
            return;
        }
        let off = |mut b: Beam, side: f32| {
            b.o += at.ng * (offset(b.o) * side);
            // A bent normal can send light through the real surface.
            (b.d.dot(at.ng) * side > 0.0).then_some(b)
        };
        if let Some(b) = off(Beam { power: b.power * at.back, ..b }.reflect(&at.curve), 1.0) {
            self.keep(b, full, 2);
        }
        let through = Beam { power: b.power * at.across, inside: at.far, ..b }.refract(&at.curve, at.eta, at.parts);
        if let Some(b) = through.and_then(|b| off(b, -1.0)) {
            self.keep(b, full, 3);
        }
    }

    /// Queue a branch, thinning out faint ones.
    fn keep(&mut self, mut b: Beam, full: f32, way: u32) {
        b.key = combine(b.key, way);
        b.lot.turn(way);
        let share = b.power.luma() / (full * FAINT);
        if !b.lot.stays(share) {
            return;
        }
        if share < 1.0 {
            b.stand_in(share);
        }
        self.next.push((b, full));
    }
}

/// Surfaces that beams meet.
fn seen(matter: &Matter, hits: [&Hit; LANES], beams: &[(Beam, f32); LANES]) -> Faces {
    let s = Fx8::from_array(from_fn(|l| beams[l].0.s));
    Faces::new(matter, hits, V3x8::from_lanes(|l| beams[l].0.d), s, Fx8::zero())
}

/// The same surfaces a small step away in two directions, for their curvature.
fn beside(matter: &Matter, hits: [&Hit; LANES], beams: &[(Beam, f32); LANES], f: &Faces) -> [Faces; 2] {
    let near: [[Hit; 2]; LANES] = from_fn(|l| {
        let (h, b) = (hits[l], &beams[l].0);
        let size = b.near.dp.iter().map(|v| v.len2()).fold(0.0, f32::max).sqrt();
        let step = size.clamp(1e-3, 0.05);
        let it = &matter.world.items[h.item as usize];
        if it.shape.strands.is_some() {
            return [*h, *h];
        }
        let inv = it.inv_at(b.s);
        let [pa, pb, pc] = it.shape.mesh.corners(h.tri as usize, b.s);
        let (e1, e2) = (pb - pa, pc - pa);
        let nn = e1.cross(e2);
        let k = 1.0 / nn.len2().max(1e-30);
        let (t0, t1) = f.ng.lane(l).basis();
        [t0, t1].map(|t| {
            let v = inv.vector(t * step);
            Hit { u: h.u + v.cross(e2).dot(nn) * k, v: h.v + e1.cross(v).dot(nn) * k, ..*h }
        })
    });
    [0, 1].map(|k| seen(matter, from_fn(|l| &near[l][k]), beams))
}

/// Curvature of the shading normals from three nearby points each.
fn curves(near: &[Faces]) -> [Curve<V3>; LANES] {
    let [a, b, c] = [&near[0], &near[1], &near[2]];
    let along = |b: &Faces| {
        let way = b.at.p - a.at.p;
        let len = way.len().max(Fx8::splat(1e-9));
        (way / len, (b.n - a.n) / len)
    };
    let ((u, du), (v, dv)) = (along(b), along(c));
    from_fn(|l| Curve { n: a.n.lane(l), ways: [u.lane(l), v.lane(l)], slopes: [du.lane(l), dv.lane(l)] })
}

//! Scattering at a surface, eight paths at a time: emission, cut-outs, light
//! through the body, direct light, and the next direction.

use super::cone::{Beside, Cone, SURE};
use super::late::ALWAYS;
use super::segment::mis;
use super::surface::{hair_bsdf, surface, Faces, Slots};
use super::{dim, told_apart, work, Chain, Errand, Pane, Paths, Store, Tracer, LANES, WAVE_DIMS};
use crate::bodies::Crossing;
use crate::camera;
use crate::cells::Cell;
use crate::frame::{Part, PARTS};
use crate::lights::{Facing, Sees};
use crate::media::offsets;
use crate::places::Asked;
use crate::spots::tells_gloss;
use crate::walk::{walk, Body, HOME};
use em_base::hash::{combine, Rng};
use em_base::sampler::Sampler8;
use em_base::{Fx8, Mx8, V3x8, V3};
use em_scene::{Material, Slot};
use em_shade::{Bsdf, Sample, Surface};
use std::array::from_fn;
use std::f32::consts::FRAC_1_PI;

/// Paths that can still add at least this share of what their first surface
/// reflects are always followed.
pub(super) const WORTHWHILE: f32 = 0.5;

/// Growth per cm of the footprint of a path that a matte body has scattered.
/// What it goes on to see need not be any finer.
pub(super) const SCATTERED: f32 = 0.15;
/// The same for other lobes by their width, and the least of it.
const OPENS: f32 = 0.3;
pub(super) const NARROW: f32 = 0.03;

/// How much more often than its share of the light calls for a companion goes
/// the way that less of it takes.
const EAGER: f32 = 4.0;

/// How well the direction of light is known that was followed beforehand and
/// is held as one direction per place, as the width of a lobe. Seen in a
/// narrower one it would be a spark where there is a soft shine.
const KNOWN: f32 = 0.1;

/// Radius of the blur, in pixels, from which on an image of the sun is so soft
/// that it belongs to all other light.
const SOFT: f32 = 24.0;

/// Up to eight paths that meet surfaces of one material.
pub(super) struct Arrival {
    /// Spare lanes repeat the last path; `active` leaves them out.
    pub idx: [u32; LANES],
    pub active: Mx8,
    /// What it means to cross the surfaces.
    pub over: Crossing,
}

/// The same while they are scattered.
pub(super) struct Packet<'l> {
    pub m: &'l Material,
    faces: &'l Faces,
    over: &'l Crossing,
    pub idx: [u32; LANES],
    pub active: Mx8,
    pub wave: u32,
    pub q: Sampler8,
    /// First sampling dimension of this wave.
    pub base: u32,
    pub beta: V3x8,
    /// Density per area with which the paths came here, as `Paths::found`.
    pub found: Fx8,
    pub bsdf: Bsdf,
    /// GGX width that its lobes have at least.
    pub blur: Fx8,
    /// Where lit places tell of its gloss too.
    pub told: Mx8,
    /// What pixels see by way of it, if it is a mirror.
    pub cone: Option<Cone>,
    /// Where light leaves the surface and the side it leaves on; differs from
    /// the hit after a walk through the body.
    pub at: V3x8,
    pub outward: V3x8,
    /// Lanes whose light went through the body, and those among them whose
    /// direct light `Glow` knows because they went far.
    sub: Mx8,
    pub far: Mx8,
    /// Lanes at the first surface of their path that shows itself.
    pub first: Mx8,
    /// Lanes that have been asked for the sun in them.
    pub shines: Mx8,
    /// Lanes that know all light their body receives but for what comes
    /// straight from lamps.
    pub settled: Mx8,
    /// What the path has got for that light.
    pub known: V3x8,
    /// Which lights can be seen from there.
    pub sees: [Sees; LANES],
    /// For whose sake it asks for light.
    pub facing: Facing,
    /// Probability that the BSDF continuation runs for this branch, scaling
    /// its sampling density in MIS when direct light is evaluated on both sides.
    pub pdf_scale: Fx8,
}

impl Packet<'_> {
    /// What it makes of light by where that comes from.
    fn faces(&self) -> Facing {
        let o = self.bsdf.outline();
        // Which lamps the rays of a pixel find in a mirror depends on how far
        // away these are, so all of them are asked.
        let body = self.cone.as_ref().map_or(o.body, |c| c.lanes.select(Fx8::one(), o.body));
        Facing { side: self.side(), body, gloss: o.gloss, mirrors: o.mirrors, width2: o.width.sq(), sees: self.sees }
    }
    /// The side from which light counts; zero if it may come from all around.
    pub fn side(&self) -> V3x8 {
        V3x8::select(self.sub | Mx8::splat(!self.m.lets_light_through()), self.outward, V3x8::zero())
    }
    /// Whether this surface carries analytic gravity-capillary water ripples.
    pub fn has_ripples(&self) -> bool {
        self.m.ripples.is_some()
    }
    /// Air-side face of a solid clear body, such as water.
    pub fn is_clear_surface(&self) -> Mx8 {
        Mx8::splat(self.m.drives(Slot::Clear) && !self.m.thin) & self.faces.outside
    }
    pub fn item(&self, l: usize) -> u32 {
        self.faces.item[l]
    }
    /// How far its normals change across what a sample stands for.
    pub fn tilt(&self) -> [V3x8; 2] {
        self.faces.tilt
    }
    /// Radius of the footprints.
    pub fn foot(&self) -> Fx8 {
        self.faces.foot
    }
    /// Where lane `l` is, as what a scout has found out: it lies in `cell` and
    /// gets its light from the side of `n`.
    pub fn asked(&self, p: &Paths, l: usize, cell: Cell, n: V3) -> Asked {
        let i = self.idx[l] as usize;
        Asked { cell, p: self.at.lane(l), n, d: p.d[i], s: p.s[i], foot: self.faces.foot.lane(l), inside: p.inside[i] }
    }
    /// Random numbers by lane for interpolating what is stored in `Cells`.
    pub fn between_cells(&self) -> impl Fn(usize) -> [f32; 3] {
        let (a, b) = self.q.get2(self.base + dim::BEAM);
        let u = [a, b, self.q.get2(self.base + dim::BEAM + 1).0].map(|u| u.to_array());
        move |l| u.map(|u| u[l])
    }
    #[inline]
    fn hair_exit_step(&self, dir: V3x8) -> V3x8 {
        let r = self.faces.at.hair_r();
        let eps = offsets(self.at);
        let t = self.faces.at.t.norm();
        let perp = dir - t * dir.dot(t);
        let plen = perp.len();
        let exit_n = V3x8::select(plen.gt(Fx8::splat(1e-4)), perp / plen, self.outward);
        exit_n * (r + eps) - self.outward * r
    }

    /// Exit offset from `at` for a ray leaving in direction `dir`. Ordinary
    /// surfaces nudge along `outward`; hair fibres step cleanly outside the
    /// cylindrical shaft on the side `dir` leaves towards so backlit TT rays
    /// never self-intersect the same strand.
    #[inline(always)]
    pub fn exit_step(&self, dir: V3x8, crossed: Mx8) -> V3x8 {
        if self.m.hair.is_some() {
            return self.hair_exit_step(dir);
        }
        let one = Fx8::one();
        self.outward * offsets(self.at).copysign(crossed.select(-one, one))
    }

    /// Sort light that lane `l` sends on, off its body and off its interface,
    /// into the parts of the picture.
    pub fn parts(&self, p: &Paths, l: usize, body: V3, gloss: V3) -> [V3; PARTS] {
        if self.first.has(l) {
            let mut light = [V3::ZERO; PARTS];
            light[Part::Body as usize] = body;
            light[Part::Gloss as usize] = gloss;
            return light;
        }
        told_apart(p.body_share[self.idx[l] as usize], body + gloss)
    }
}

impl Tracer<'_> {
    /// Scatter the paths of one arrival at `f`, group `g` of a look-up.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn scatter(&mut self, p: &mut Paths, m: &Material, f: &Faces, a: &Arrival, slots: &Slots, g: usize, wave: u32) {
        let (idx, mut active) = (a.idx, a.active);
        let q = p.sampler(&idx);
        let base = camera::DIMS + wave * WAVE_DIMS;
        let slot = |s: Slot| slots[s as usize][g];
        let beta = V3x8::load_at(&p.beta, &idx);

        // Cut-outs: the ray carries on as if nothing were there.
        if m.drives(Slot::Opacity) {
            let solid = q.get2(base + dim::CUT).0.lt(slot(Slot::Opacity));
            p.pass_through(&idx, active & !solid, f);
            active = active & solid;
            if !active.any() {
                return;
            }
        }
        if m.emits() {
            let e = V3x8::new(slot(Slot::EmitR), slot(Slot::EmitG), slot(Slot::EmitB));
            let e = beta * e * self.left_to_paths(p, &idx, active, f, e.luma() * slot(Slot::Opacity));
            active.each().map(|l| (l, idx[l] as usize)).for_each(|(l, i)| p.add(i, e.lane(l), p.way[i]));
        }

        let lampless = self.errand == Errand::Place(Store::Bounced) && wave == 0;
        let scout = matches!(self.errand, Errand::Scout(_));
        let mut surf = surface(m, slots, g);
        if m.drives(Slot::Haze) {
            surf.pick_lobe(q.get2(base + dim::CUT).1);
        }
        surf.blur = Fx8::load_at(&p.blur, &idx);
        let wo = -V3x8::load_at(&p.d, &idx);
        let bsdf = if m.hair.is_some() {
            hair_bsdf(m, slots, g, surf.blur, f, wo, a.over.eta)
        } else {
            Bsdf::new(&surf, f.n, f.at.t, wo, a.over.eta)
        };
        let mirror = active & bsdf.is_pure_mirror() & Mx8::splat(self.errand != Errand::Scout(Store::Bounced) && self.set.caustics > 0.0);
        let cone = self.cone(p, &idx, f, &a.over, &bsdf, mirror, m.thin);
        let (at, outward) = (f.at.p, f.ng);
        let (pdf, way) = (Fx8::load_at(&p.pdf, &idx), at - V3x8::load_at(&p.from, &idx));
        let r2 = way.len2().max(Fx8::splat(1e-8));
        let met = pdf * way.dot(outward).abs() / (r2 * r2.sqrt());
        let shown = active & p.unmet(&idx);
        let mut k = Packet {
            m,
            faces: f,
            over: &a.over,
            idx,
            active,
            wave,
            q,
            base,
            beta,
            found: pdf.lt(Fx8::zero()).select(Fx8::splat(f32::INFINITY), met),
            first: shown & !bsdf.is_see_through(),
            shines: Mx8::splat(false),
            bsdf,
            blur: surf.blur,
            told: tells_gloss(&surf),
            cone,
            at,
            outward,
            sub: Mx8::splat(false),
            far: Mx8::splat(lampless),
            settled: Mx8::splat(false),
            known: V3x8::zero(),
            sees: [Sees::ALL; LANES],
            facing: Facing::matte(V3x8::zero()),
            pdf_scale: Fx8::one(),
        };
        let (blur, half) = if shown.any() { self.patch(p, &idx, k.at) } else { (Fx8::zero(), Fx8::zero()) };
        let disc = blur / (half * 2.0).max(Fx8::splat(1e-9));
        // Only direct views from the lens go into unfiltered `Part::Shine`.
        // Behind refractions or curved mirrors a pixel's pupil cone spans many
        // ripples while curvature inflates `half`, so the sun there belongs in
        // `Part::Gloss` where the filter cleans it along facet boundaries.
        self.shine(p, &mut k, shown & p.straight(&idx) & disc.lt(Fx8::splat(SOFT)));
        let disc = disc.to_array();
        // What it shows instead of itself is blurred by where that seems to be.
        for (l, i) in (shown & !k.first).each().map(|l| (l, idx[l] as usize)).filter(|(_, i)| p.beside[*i] == Beside::Lens) {
            p.pane[i] = Pane { d: p.d[i], way: p.depth[i], disc: disc[l] };
        }
        // First rough surface: record what the denoiser should respect.
        if k.first.any() {
            let (body, gloss) = k.bsdf.albedo();
            (k.beta * body).store_at(&mut p.body, &idx, k.first);
            (k.beta * gloss).store_at(&mut p.gloss, &idx, k.first);
            k.bsdf.normal().store_at(&mut p.normal, &idx, k.first);
            for (l, i) in k.first.each().map(|l| (l, idx[l] as usize)) {
                p.disc[i] = p.disc[i].min(if p.beside[i] == Beside::Unknown { self.image(p, i, p.depth[i]) } else { disc[l] });
            }
            k.first.each().for_each(|l| p.glance[idx[l] as usize] = p.work[idx[l] as usize]);
            if self.errand == Errand::Glance {
                k.active = k.active & !k.first;
            }
        }
        self.end_in_blur(p, &mut k);
        if !k.active.any() {
            return;
        }
        self.settle(p, &mut k);
        let mut split = Mx8::splat(false);
        if m.drives(Slot::Sss) && m.hair.is_none() {
            let share = slot(Slot::Sss).saturate();
            if !(lampless || scout) {
                self.glow(p, &k, &surf, share);
            }
            if !scout {
                split = k.active & k.first & !k.settled & (k.bsdf.p_body() * share).gt(Fx8::zero());
            }
            if split.any() {
                self.split_body_direct(p, &mut k, &surf, share, split, lampless);
            } else {
                self.through_body(p, &mut k, &surf, share);
            }
        }
        k.bsdf.skip_body(k.settled);
        if !split.all() {
            let saved = k.sees;
            self.see(p, &mut k);
            if split.any() {
                k.sees = from_fn(|l| if split.has(l) { saved[l] } else { k.sees[l] });
            }
        }
        k.facing = k.faces();

        let rest = k.active & !split;
        if !scout && rest.any() {
            self.direct_on(p, &k, rest, true);
        }
        if !(lampless || scout) && rest.any() {
            self.focused_on(p, &k, rest);
        }
        self.onward(p, &k);
    }

    /// Share of the light of luminous surfaces at `f` that is left to the paths
    /// that come upon them, where these have the luminance `lum`: whoever sent
    /// the paths may have asked for it.
    fn left_to_paths(&self, p: &Paths, idx: &[u32; LANES], active: Mx8, f: &Faces, lum: Fx8) -> Fx8 {
        let at = |l: usize| (f.item[l], f.tri[l], !f.outside.has(l));
        let asked = |l: usize| active.has(l) && p.pdf[idx[l] as usize] >= 0.0 && self.r.lights.asks_body(at(l));
        if !(0..LANES).any(asked) {
            return Fx8::one();
        }
        let from = V3x8::load_at(&p.from, idx);
        let (lit, _) = self.r.lights.at(from, &p.facing(idx)).without_sun(p.split_sun(idx));
        let on_body = Fx8::from_array(from_fn(|l| if asked(l) { lit.on_body(l, at(l), lum.lane(l)) } else { 0.0 }));
        let way = f.at.p - from;
        let r2 = way.len2();
        let per_angle = r2 * r2.sqrt() / way.dot(f.ng).abs().max(Fx8::splat(1e-12));
        mis(Fx8::load_at(&p.pdf, idx), on_body * per_angle)
    }

    /// At first hits on a translucent body, evaluate direct light at the entry
    /// surface (gloss and unsplit diffuse) and after the walk deterministically
    /// so neither suffers Bernoulli spikes, while picking one side for the
    /// indirect continuation.
    fn split_body_direct(&mut self, p: &mut Paths, k: &mut Packet, surf: &Surface, share: Fx8, split: Mx8, lampless: bool) {
        let (entry_bsdf, entry_beta, entry_at, entry_outward, entry_far) = (k.bsdf, k.beta, k.at, k.outward, k.far);
        let prob = k.bsdf.p_body() * share;
        let u = k.q.get1(k.base + dim::BODY);
        let sub = k.active & u.lt(prob);

        // 1. Entry surface direct light at unit weight (no 1/(1-prob) spike).
        let entry = split & prob.lt(Fx8::splat(1.0 - 1e-6));
        k.bsdf.split_body(split.select(share, Fx8::zero()));
        k.pdf_scale = split.select(prob.inv(), Fx8::one());
        self.see(p, k);
        let entry_sees = k.sees;
        if entry.any() {
            k.facing = k.faces();
            self.direct_on(p, k, entry, false);
            if !lampless {
                self.focused_on(p, k, entry);
            }
        }
        k.bsdf = entry_bsdf;

        // 2. Walk through the body for all first-hit SSS lanes and for deeper
        //    lanes chosen by Russian roulette.
        let walked = split | sub;
        let entry_way: [f32; LANES] = from_fn(|l| p.way[k.idx[l] as usize]);
        let (gain, exit_p, exit_n, exit_far, walk_way) = self.walk_lanes(p, k, surf, walked);

        // 3. Exit direct light at exact `share` weight (no 1/prob amplification).
        k.at = exit_p;
        k.outward = exit_n;
        k.bsdf = Bsdf::matte(exit_n);
        k.beta = entry_beta * entry_bsdf.pass() * gain * share;
        k.far = entry_far | exit_far;
        k.sub = split;
        k.pdf_scale = split.select(prob, Fx8::one());
        let exited = split & gain.max_comp().gt(Fx8::zero());
        for l in exited.each() {
            p.way[k.idx[l] as usize] = entry_way[l] + walk_way[l];
        }
        self.see(p, k);
        let exit_sees = k.sees;
        if exited.any() {
            k.facing = k.faces();
            self.direct_on(p, k, exited, true);
            if !lampless {
                self.focused_on(p, k, exited);
            }
        }

        // 4. Pick one branch for the indirect continuation (and deeper lanes).
        k.sub = sub;
        for l in walked.each() {
            p.way[k.idx[l] as usize] = entry_way[l] + if k.sub.has(l) { walk_way[l] } else { 0.0 };
        }
        let straight = entry_beta / prob.inv().max(Fx8::splat(1e-6));
        let moved = entry_beta * entry_bsdf.pass() * gain * (share / prob.max(Fx8::splat(1e-6)));
        k.beta = V3x8::select(k.sub, moved, straight);
        k.far = entry_far | (k.sub & exit_far);
        k.at = V3x8::select(k.sub, exit_p, entry_at);
        k.outward = V3x8::select(k.sub, exit_n, entry_outward);
        k.bsdf = Bsdf::select(k.sub, &Bsdf::matte(exit_n), &entry_bsdf);
        k.bsdf.split_body(k.sub.select(Fx8::zero(), share));
        k.pdf_scale = split.select(k.sub.select(prob, prob.inv()), Fx8::one());
        k.sees = from_fn(|l| if k.sub.has(l) { exit_sees[l] } else { entry_sees[l] });
    }

    /// Part of the diffuse light travels through the body first: pick lanes
    /// in proportion and move them to where their light comes out.
    fn through_body(&mut self, p: &mut Paths, k: &mut Packet, surf: &Surface, share: Fx8) {
        let prob = k.bsdf.p_body() * share;
        let u = k.q.get1(k.base + dim::BODY);
        k.sub = k.active & u.lt(prob);
        let straight = k.beta / prob.inv().max(Fx8::splat(1e-6));
        if k.sub.any() {
            let (gain, exit_p, exit_n, exit_far, walk_way) = self.walk_lanes(p, k, surf, k.sub);
            for l in k.sub.each() {
                p.way[k.idx[l] as usize] += walk_way[l];
            }
            let moved = k.beta * k.bsdf.pass() * gain * (share / prob.max(Fx8::splat(1e-6)));
            k.beta = V3x8::select(k.sub, moved, straight);
            k.far = k.far | exit_far;
            k.at = V3x8::select(k.sub, exit_p, k.at);
            k.outward = V3x8::select(k.sub, exit_n, k.outward);
            k.bsdf = Bsdf::select(k.sub, &Bsdf::matte(exit_n), &k.bsdf);
        } else {
            k.beta = straight;
        }
        k.bsdf.split_body(k.sub.select(Fx8::zero(), share));
    }

    /// Random walk through a translucent body for `lanes`.
    fn walk_lanes(&self, p: &mut Paths, k: &Packet, surf: &Surface, lanes: Mx8) -> (V3x8, V3x8, V3x8, Mx8, [f32; LANES]) {
        let f = k.faces;
        let color = surf.color.to_lanes();
        let tint = self.r.lights.at(k.at, &Facing::matte(V3x8::zero())).tint().to_lanes();
        let (pw, nn) = (k.at.to_lanes(), k.outward.to_lanes());
        let mut gain = [V3::ZERO; LANES];
        let (mut exit_p, mut exit_n) = (pw, f.n.to_lanes());
        let mut walk_way = [0.0f32; LANES];
        let mut far = 0;
        for l in lanes.each() {
            let i = k.idx[l] as usize;
            let mut rng = Rng::new(combine(p.seed[i] ^ p.index[i].wrapping_mul(0x51f1), 131 + k.wave));
            let body = Body::new(color[l], k.m.sss_radius);
            let (out, steps) =
                walk(&self.r.matter.world, f.item[l], p.s[i], (pw[l], nn[l]), &body, p.beta[i] * tint[l], HOME, &mut rng);
            p.work[i] += work::BELOW * steps as f32;
            if let Some(e) = out {
                (gain[l], exit_p[l], exit_n[l]) = (e.weight, e.p, e.n);
                walk_way[l] = e.way * k.m.slows();
                far |= (self.r.glow.is_far(f.item[l], (e.p - pw[l]).len()) as u32) << l;
            }
        }
        (V3x8::from_lanes(|l| gain[l]), V3x8::from_lanes(|l| exit_p[l]), V3x8::from_lanes(|l| exit_n[l]), Mx8::from_bits(far), walk_way)
    }

    /// Light that has crossed the body from far away.
    fn glow(&self, p: &mut Paths, k: &Packet, surf: &Surface, share: Fx8) {
        let u = k.between_cells();
        let f = k.faces;
        let (po, no, foot) = (f.at.po.to_lanes(), f.at.no.to_lanes(), (f.foot_o * 2.0).to_array());
        let light = V3x8::from_lanes(|l| self.r.glow.at(f.item[l], po[l], no[l], foot[l], u(l)));
        let light = k.beta * k.bsdf.pass() * surf.color * light * (share * FRAC_1_PI);
        let lit = k.active & light.max_comp().gt(Fx8::zero());
        let light = light.to_lanes();
        for l in lit.each() {
            // It has crossed the body on a way that nobody knows.
            p.add_parts(k.idx[l] as usize, &k.parts(p, l, light[l], V3::ZERO), ALWAYS);
        }
    }

    /// Light that arrives through glass or off mirrors, followed beforehand.
    fn focused_on(&self, p: &mut Paths, k: &Packet, active: Mx8) {
        let (pos, nn, foot) = (k.at.to_lanes(), k.outward.to_lanes(), (k.faces.foot * 2.0).to_array());
        let (hue, u) = (self.hue(p, &k.idx, k.at, k.outward), k.between_cells());
        let mut found = [None; LANES];
        for l in (active & !k.bsdf.is_pure_mirror()).each() {
            found[l] = self.r.caustics.seen(k.faces.item[l], pos[l], hue.lane(l), nn[l], foot[l], u(l));
        }
        if found.iter().all(|f| f.is_none()) {
            return;
        }
        let known = if self.set.exact { 0.0 } else { KNOWN };
        let e = k.bsdf.eval_softened(Fx8::splat(known), V3x8::from_lanes(|l| found[l].map_or(V3::Y, |f| -f.d)));
        let flux = V3x8::from_lanes(|l| found[l].map_or(V3::ZERO, |f| f.flux));
        let (fd, fg) = ((k.beta * e.diffuse * flux).to_lanes(), (k.beta * e.glossy * flux).to_lanes());
        for l in (0..LANES).filter(|&l| found[l].is_some()) {
            let (i, light) = (k.idx[l] as usize, k.parts(p, l, fd[l], fg[l]));
            p.light.iter_mut().zip(light).for_each(|(sum, light)| sum[i] += light);
            if p.log.is_some() {
                let one = combine(p.seed[i] ^ p.index[i].wrapping_mul(0x9e37), 57 + k.wave);
                let (sun, way) = self.r.caustics.way(k.faces.item[l], pos[l], nn[l], foot[l], u(l), one);
                let (edge, way) = (p.is_unmet(i), p.way[i] + way);
                p.log.iter_mut().for_each(|log| {
                    log.note(i, &light.map(|c| c * sun), ALWAYS, edge);
                    log.note(i, &light.map(|c| c * (V3::ONE - sun)), way, edge);
                });
            }
        }
    }

    /// Choose each path's next direction, or end it.
    fn onward(&mut self, p: &mut Paths, k: &Packet) {
        let (du, dv, lobe) = k.q.get3(k.base + dim::LOBE);
        let mut s = k.bsdf.sample(lobe, du, dv);
        if matches!(self.errand, Errand::Picture | Errand::Glance) && k.m.drives(Slot::Clear) {
            self.accompany(p, k, lobe, &mut s);
        }
        self.go(p, k, &k.idx, k.active, &s);
    }

    /// What is seen in glass and what is seen through it are both there all
    /// over a pixel. Paths from the lens that had to choose would show now one
    /// and now the other. So they go the way that more of the light takes, as
    /// `s` says then, and companions go the other, which they do not split up
    /// again: always at the first surface, and at later ones, of which there
    /// may be many, by a `chance`.
    fn accompany(&mut self, p: &mut Paths, k: &Packet, chance: Fx8, s: &mut Sample) {
        let (both, [back, across]) = k.bsdf.both_ways();
        let own = |i: u32| p.is_unmet(i as usize) && p.of[i as usize] == i;
        let both = k.active & both & Mx8::from_bits((0..LANES).fold(0, |m, l| m | (own(k.idx[l]) as u32) << l));
        if !both.any() {
            return;
        }
        let more = back.weight.luma().gt(across.weight.luma());
        *s = Sample::select(both, &Sample::select(more, &back, &across), s);
        let mut other = Sample::select(more, &across, &back);
        let often = if k.wave == 0 { Fx8::one() } else { (other.weight.luma() * EAGER).min(Fx8::one()) };
        other.weight = other.weight / often;
        let sent = both & chance.lt(often);
        let mut idx = k.idx;
        sent.each().for_each(|l| idx[l] = p.split(k.idx[l] as usize));
        self.go(p, k, &idx, sent, &other);
    }

    /// Paths `idx`, which are at `k`, leave it as `s` says.
    fn go(&mut self, p: &mut Paths, k: &Packet, idx: &[u32; LANES], active: Mx8, s: &Sample) {
        let f = k.faces;
        let (zero, one) = (Fx8::zero(), Fx8::one());
        let mut beta = k.beta * s.weight;
        // Roulette by how much a path can still add to what its first surface
        // shows: light that fell on dark leaves twice is hardly worth a ray.
        let rr = k.q.get2(k.base + dim::ROULETTE).0;
        let shown = (V3x8::load_at(&p.body, idx) + V3x8::load_at(&p.gloss, idx)).max_comp();
        let worth = beta.max_comp() / (shown * WORTHWHILE).max(Fx8::splat(1e-6));
        let keep = if k.wave == 0 { one } else { worth.clamp(0.0, 1.0) };
        let keep = p.log.as_ref().map_or(keep, |log| log.keeps(&p.way, idx, worth, keep));
        let alive = active & s.valid & rr.lt(keep) & beta.max_comp().gt(zero);
        beta = beta / keep.max(Fx8::splat(1e-6));
        beta.store_at(&mut p.beta, idx, alive);

        // Straight through a pane, where shadow rays go too.
        let crossed = s.crossed & !k.sub;
        let straight = alive & crossed & s.mirror & Mx8::splat(k.m.thin);
        p.pass_by(idx, straight, f);
        // A bumped normal can send light through the real surface.
        let side = s.wi.dot(k.outward);
        let below = side.lt(zero);
        let mut on = alive & !straight & ((below & crossed) | !(below | crossed));
        let clear = k.m.drives(Slot::Clear);
        let bounced = on & if clear { s.diffuse } else { on };
        for l in bounced.each() {
            p.turns[idx[l] as usize] += 1;
        }
        let spent = |l: usize| p.turns[idx[l] as usize] as u32 >= self.set.bounces;
        on = on & !Mx8::from_bits(bounced.each().filter(|&l| spent(l)).fold(0, |m, l| m | 1 << l));
        if clear && !k.m.thin {
            k.over.store(&mut p.inside, idx, on & crossed & !s.diffuse);
        }

        p.turn8(idx, on, k.at + k.exit_step(s.wi, crossed), s.wi);
        let alone = k.cone.as_ref().map_or(Fx8::splat(SURE), |c| c.going(crossed));
        s.mirror.select(-alone, s.pdf * k.pdf_scale).store_at(&mut p.pdf, idx, on);
        p.face(idx, on, &k.facing);
        let found = k.found / side.abs().max(Fx8::splat(1e-6));
        (s.diffuse | k.told).select(found, Fx8::splat(f32::INFINITY)).store_at(&mut p.found, idx, on);
        f.foot.store_at(&mut p.foot, idx, on);
        self.softened(k.blur, s.width).store_at(&mut p.blur, idx, on);
        let refracted = crossed & !s.diffuse & Mx8::splat(clear && !k.m.thin);
        let opened = refracted.select(
            (s.width * (one - k.over.eta.recip()).abs() * (OPENS * 0.5)).min(Fx8::splat(SCATTERED)),
            (s.width * OPENS).clamp(NARROW, SCATTERED),
        );
        Fx8::load_at(&p.spread, idx).max(opened).store_at(&mut p.spread, idx, on & !s.mirror);
        if (on & s.mirror).any() {
            // Balls and drops show all around them within a few pixels.
            let turn = f.foot * f.at.roundness().abs() / f.at.scale;
            let bend = crossed.select((one - k.over.eta.recip()).abs(), Fx8::splat(2.0));
            (Fx8::load_at(&p.fan, idx) + turn * bend).store_at(&mut p.fan, idx, on & s.mirror);
        }
        let pure = k.bsdf.is_pure_mirror();
        let has_sun = self.r.lights.splits_sun();
        for l in on.each() {
            let i = idx[l] as usize;
            p.beside[i] = Beside::Unknown;
            p.split_sun[i] = k.first.has(l) && has_sun;
            p.chain[i] = match (pure.has(l), p.chain[i]) {
                (true, Chain::Seen) if k.shines.has(l) && !crossed.has(l) => Chain::Shone,
                (true, Chain::Seen) => Chain::Seen,
                (true, _) => Chain::Past(f.item[l]),
                (false, _) if k.far.has(l) => Chain::Crossed,
                (false, _) if k.shines.has(l) && !s.diffuse.has(l) && !crossed.has(l) => Chain::Shone,
                // Bounced rays crossing a clear body whose caustics are owned
                // must stay `Past` even if filtered bump widened its lobe.
                (false, prev) if prev != Chain::Seen && !s.diffuse.has(l) && self.r.caustics.owns_item(f.item[l]) => Chain::Past(f.item[l]),
                (false, _) if s.mirror.has(l) => Chain::Seen,
                (false, _) => Chain::Wide,
            };
            if let Some(log) = p.log.as_mut().filter(|_| p.body_share[i].is_some()) {
                log.wander(i);
            }
            if k.first.has(l) {
                p.body_share[i] = Some(s.body.lane(l));
            }
            p.goes_on[i] = true;
        }
        if let Some(cone) = &k.cone {
            cone.store(p, idx, on & s.mirror, crossed);
        }
    }
}

#[cfg(test)]
mod tests {
    use crate::{render, Part, Settings, ShotCache};
    use em_base::{v3, Xf, V3};
    use em_field::Graph;
    use em_geo::{shapes, Shape};
    use em_scene::{Camera, Item, Light, LightShape, Material, Scene, Slot};
    use std::sync::Arc;

    fn glossy_wax(sss: f32) -> Scene {
        let vals = [
            (Slot::ColorR, 0.9),
            (Slot::ColorG, 0.75),
            (Slot::ColorB, 0.5),
            (Slot::Spec, 0.5),
            (Slot::Rough, 0.25),
            (Slot::Coat, 0.5),
            (Slot::Sss, sss),
        ];
        let mut g = Graph::new();
        let outs: Vec<_> = vals.iter().map(|&(_, v)| g.k(v)).collect();
        let m = Arc::new(Material {
            program: g.compile(&outs),
            slots: vals.iter().map(|s| s.0).collect(),
            sss_radius: v3(1.5, 1.0, 0.6),
            ..Material::default()
        });
        let box_item = Item {
            shape: Arc::new(Shape::new(shapes::rounded_box(v3(6.0, 6.0, 2.0), 0.2, 2))),
            xf: [Xf::ID; 2],
            materials: vec![m],
            id: 1,
            light: None,
            no_shadow: false,
            off_camera: false,
        };
        let bulb = Light::new(LightShape::Sphere { c: v3(0.0, 1.0, 10.0), r: 0.5 }, V3::splat(2e3));
        Scene {
            items: vec![box_item],
            lights: vec![bulb],
            camera: Camera { xf: [Xf::look_at(v3(0.0, 0.0, 12.0), V3::ZERO, V3::Y); 2], fstop: 64.0, focus: [12.0; 2], ..Camera::default() },
            ..Scene::default()
        }
    }

    #[test]
    fn glossy_sss_direct_is_always_evaluated_and_unbiased() {
        let one = Settings { w: 32, h: 32, spp: 1, bounces: 1, exact: true, ..Settings::default() };
        let with_sss_1 = render(&glossy_wax(1.0), &mut ShotCache::default(), &one);
        let no_sss_1 = render(&glossy_wax(0.0), &mut ShotCache::default(), &one);
        let n = one.w * one.h;
        let zeros = (0..n).filter(|&i| no_sss_1.light(Part::Gloss, i).luma() > 0.01 && with_sss_1.light(Part::Gloss, i).luma() == 0.0).count();
        // Without deterministic first-hit splitting, ~85% of 1-spp pixels miss entry gloss.
        assert_eq!(zeros, 0, "expected every glossy SSS pixel to evaluate entry direct gloss");

        // With bounces = 2, NEE and BSDF MIS terms combine and must agree with no-SSS gloss.
        let two = Settings { w: 32, h: 32, spp: 16, bounces: 2, exact: true, ..Settings::default() };
        let with_sss = render(&glossy_wax(1.0), &mut ShotCache::default(), &two);
        let no_sss = render(&glossy_wax(0.0), &mut ShotCache::default(), &two);
        let sum_sss: f32 = (0..n).map(|i| with_sss.light(Part::Gloss, i).luma()).sum();
        let sum_ref: f32 = (0..n).map(|i| no_sss.light(Part::Gloss, i).luma()).sum();
        let rel = (sum_sss - sum_ref).abs() / sum_ref;
        assert!(rel < 0.02, "gloss mean mismatch: sss={sum_sss} ref={sum_ref} (rel={rel:.4})");
    }
}

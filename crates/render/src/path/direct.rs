//! Next-event estimation: light that comes to a path vertex straight from
//! lamps and sky, or from places that lamps light up.

use super::late::{since, ALWAYS};
use super::scatter::Packet;
use super::shadow::ShadowRay;
use super::{dim, Chain, Errand, Paths, Tracer, LANES, WORTH};
use crate::frame::Part;
use crate::lights::{Lit, Looks};
use crate::matter::Sight;
use em_base::hash::{combine, unit};
use em_base::{Fx8, Ix8, Mx8, V3x8};
use em_shade::Eval;
use std::array::from_fn;
use std::f32::consts::FRAC_1_PI;

/// Points on lights that are compared for every shadow ray.
const LOOKS: usize = 4;
/// Most candidates in one choice: `LOOKS` on lamps and sky, the sun, and a lit
/// place.
const CAP: usize = LOOKS + 2;

/// Looks to choose from.
struct Choice {
    n: usize,
    /// Light that each is expected to send on, their sum, and the heaviest.
    w: [Fx8; CAP],
    sum: Fx8,
    max_w: Fx8,
    max_likely: Fx8,
    max_i: Ix8,
    looks: [Looks; CAP],
    /// What body and interface make of a radiance of one.
    body: [V3x8; CAP],
    gloss: [V3x8; CAP],
}

/// The look that each lane has kept, with what it stands for.
struct Kept {
    looks: Looks,
    body: V3x8,
    gloss: V3x8,
    /// Slot in `Choice` from which this look came.
    which: Ix8,
}

impl Kept {
    #[inline(always)]
    fn none() -> Kept {
        Kept { looks: Looks::none(), body: V3x8::zero(), gloss: V3x8::zero(), which: Ix8::splat(-1) }
    }

    #[inline(always)]
    fn select_in(&mut self, take: Mx8, looks: &Looks, body: V3x8, gloss: V3x8, which: Ix8) {
        self.looks = Looks::select(take, looks, &self.looks);
        self.body = V3x8::select(take, body, self.body);
        self.gloss = V3x8::select(take, gloss, self.gloss);
        self.which = take.select_int(which, self.which);
    }

    #[inline(always)]
    fn select(m: Mx8, a: &Kept, b: &Kept) -> Kept {
        Kept {
            looks: Looks::select(m, &a.looks, &b.looks),
            body: V3x8::select(m, a.body, b.body),
            gloss: V3x8::select(m, a.gloss, b.gloss),
            which: m.select_int(a.which, b.which),
        }
    }

    #[inline(always)]
    fn scale(&mut self, k: Fx8) {
        self.body = self.body * k;
        self.gloss = self.gloss * k;
    }
}

impl Choice {
    #[inline(always)]
    fn new() -> Choice {
        let dark = [V3x8::zero(); CAP];
        Choice {
            n: 0,
            w: [Fx8::zero(); CAP],
            sum: Fx8::zero(),
            max_w: Fx8::zero(),
            max_likely: Fx8::zero(),
            max_i: Ix8::splat(-1),
            looks: [Looks::none(); CAP],
            body: dark,
            gloss: dark,
        }
    }

    /// Weigh another look of the lanes `seen`.
    #[inline(always)]
    fn offer(&mut self, seen: Mx8, found: Looks, body: V3x8, gloss: V3x8) {
        let counts = seen.select(((body.abs() + gloss) * found.radiance).luma() * found.likely, Fx8::zero());
        let more = counts.gt(self.max_w);
        self.max_w = more.select(counts, self.max_w);
        self.max_likely = more.select(found.likely, self.max_likely);
        self.max_i = more.select_int(Ix8::splat(self.n as i32), self.max_i);
        self.w[self.n] = counts;
        self.sum += counts;
        (self.looks[self.n], self.body[self.n], self.gloss[self.n]) = (found, body, gloss);
        self.n += 1;
    }

    fn sum(&self) -> Fx8 {
        self.sum
    }

    /// Each lane keeps one look, in proportion to its light (Talbot et al.
    /// 2005). In a row, not one against the other as they come: so numbers
    /// `chance` that are spread evenly spread the looks evenly over a lamp.
    #[inline(always)]
    fn pick(&self, chance: Fx8) -> Kept {
        let (sum, zero, tiny) = (self.sum, Fx8::zero(), Fx8::splat(1e-30));
        let at = chance * sum;
        let mut kept = Kept::none();
        let mut from = zero;
        for i in 0..self.n {
            let wi = self.w[i];
            let take = from.le(at) & wi.gt(zero);
            let per = sum / wi.max(tiny);
            kept.select_in(take, &self.looks[i], self.body[i] * per, self.gloss[i] * per, Ix8::splat(i as i32));
            from += wi;
        }
        kept
    }

    /// Keep two distinct looks without replacement (Horvitz-Thompson inclusion).
    /// Any candidate with more than half of the total weight is always taken
    /// at unit weight, and the second ray picks from the rest; when the
    /// dominant light is open and far stronger than the rest, the second ray is
    /// skipped probabilistically with inverse-probability weighting. Otherwise
    /// two draws half a row apart never collide.
    #[inline(always)]
    fn pick_two(&self, chance: Fx8, second: Option<Fx8>) -> (Kept, Kept, Mx8) {
        let (sum, zero, tiny) = (self.sum, Fx8::zero(), Fx8::splat(1e-30));
        let heavy = (self.max_w * 2.0).gt(sum);
        let (mut one, mut two, mut has_two) = if !heavy.all() {
            let mut a = self.pick(chance);
            let mut b = self.pick((chance + 0.5).fract());
            let both = !a.which.eq(b.which);
            let half = both.select(Fx8::splat(0.5), Fx8::one());
            a.scale(half);
            b.scale(half);
            (a, b, both)
        } else {
            (Kept::none(), Kept::none(), Mx8::splat(false))
        };
        if heavy.any() {
            let mut rem = zero;
            for i in 0..self.n {
                rem += Ix8::splat(i as i32).eq(self.max_i).select(zero, self.w[i]);
            }
            let (keep_two, inv_q2) = match second {
                Some(u2) => {
                    let dom = self.max_w * self.max_likely.sq();
                    let q2 = (rem * 3.0 / dom.max(tiny)).clamp(0.25, 1.0);
                    (rem.gt(zero) & u2.lt(q2), q2.recip())
                }
                None => (rem.gt(zero), Fx8::one()),
            };
            let at = chance * rem;
            let mut heavy_one = Kept::none();
            let mut heavy_two = Kept::none();
            let mut from = zero;
            for i in 0..self.n {
                let is_max = Ix8::splat(i as i32).eq(self.max_i);
                heavy_one.select_in(is_max, &self.looks[i], self.body[i], self.gloss[i], self.max_i);
                let wi = is_max.select(zero, self.w[i]);
                let take = from.le(at) & wi.gt(zero);
                let per = rem * inv_q2 / wi.max(tiny);
                heavy_two.select_in(take, &self.looks[i], self.body[i] * per, self.gloss[i] * per, Ix8::splat(i as i32));
                from += wi;
            }
            if heavy.all() {
                return (heavy_one, heavy_two, keep_two);
            }
            one = Kept::select(heavy, &heavy_one, &one);
            two = Kept::select(heavy, &heavy_two, &two);
            has_two = (heavy & keep_two) | (!heavy & has_two);
        }
        (one, two, has_two)
    }
}

impl Packet<'_> {
    /// What the body sends on of a look, less what it would if it sent all light
    /// on alike. Paths that settle know only how much light there is, not where
    /// it comes from; but rough bodies send more of it back there.
    #[inline(always)]
    fn uneven(&self, found: &Looks, e: &Eval) -> V3x8 {
        e.diffuse - self.bsdf.albedo().0 * (found.d.dot(self.bsdf.normal()).max(Fx8::zero()) * FRAC_1_PI)
    }
}

impl Tracer<'_> {
    /// Each lane looks at a few points on lights and at a lit place, and asks
    /// for a shadow ray to one of them. Where the path meets the scene first it
    /// asks for two when `two` is set: there a shadow ray is a small part of
    /// what the path costs, and shadows with soft edges or competing sun and
    /// sky most of its noise.
    ///
    /// The sun is evaluated once on its own rather than duplicated across looks:
    /// its disc is too small for several looks to differ, leaving all four looks
    /// to sample the sky, windows and lamps.
    pub(super) fn direct_on(&mut self, p: &Paths, k: &Packet, active: Mx8, two: bool) {
        let rough = active & !k.bsdf.is_pure_mirror();
        let lanes = k.cone.as_ref().map_or(rough, |c| rough | (active & c.lanes));
        if !lanes.any() {
            return;
        }
        let spot = (k.wave + 1 < self.set.bounces && !self.r.spots.is_empty()).then(|| k.q.get2(k.base + dim::SPOT));
        if let Some((u, _)) = spot {
            self.r.spots.ahead(u);
        }
        let lit = self.r.lights.at(k.at, &k.facing);
        let has_sun = self.r.lights.splits_sun();
        let (rest, rest_share) = lit.without_sun(Mx8::splat(has_sun));
        // Every path has a lamp and a place on it of its own, spread as evenly
        // as can be. The look that finds it is the one to be kept if all send
        // the same; the others go to the other quarters, of the lamps as well
        // as of each lamp.
        let (u, v, lamp) = k.q.get3(k.base + dim::LIGHT);
        let (zero, tiny) = (Fx8::zero(), Fx8::splat(1e-30));
        let (right, up) = ((u * 2.0).floor(), (v * 2.0).floor());
        let diagonal = self.r.lights.has_square_lights();
        // On square-parameterised lights, cyclic order `(0,0),(1,0),(1,1),(0,1)`
        // pairs diagonally opposite quarters. On round lights (`u = r^2`,
        // `v = angle`), row-major order keeps the radius matched at opposite
        // angles.
        let own = if diagonal { up * 2.0 + (right - up).abs() } else { up * 2.0 + right };
        let (sun_uv, pick_u) = if has_sun {
            let (su, sv, lu) = k.q.get3(k.base + dim::LOOK);
            ((su, sv), lu)
        } else {
            ((zero, zero), k.q.get1(k.base + dim::LOOK))
        };
        let chance = (own + pick_u) * (1.0 / LOOKS as f32);
        let mut choice = Choice::new();
        // Where lamps have bodies, no lamp lights its own.
        let own_lamp = p.log.as_ref().map(|_| Ix8::from_array(from_fn(|l| self.r.scene.items[k.item(l) as usize].light.map_or(-1, |i| i as i32))));
        // A path that already left a rough surface must not ask a clear surface
        // for a light whose caustics through that item are already accounted
        // for, even when filtered bump relief widens its lobe at bounce scale.
        let bounced = Mx8::from_bits((0..LANES).fold(0, |m, l| m | ((p.chain[k.idx[l] as usize] != Chain::Seen) as u32) << l));
        let owned_by_caustics = |found: &Looks| {
            if !(bounced & found.at_lamp()).any() {
                return Mx8::splat(false);
            }
            let lamps = found.lamp.to_array();
            Mx8::from_bits((0..LANES).fold(0, |m, l| {
                let skip = bounced.has(l) && lamps[l] >= 0 && self.r.caustics.owns(lamps[l] as u32, k.item(l));
                m | (skip as u32) << l
            }))
        };
        let mut offer_look = |found: Looks, seen: Mx8, mis_pdf: Fx8, scale: Fx8| {
            let seen = seen & !owned_by_caustics(&found);
            if !seen.any() {
                return;
            }
            let mut e = k.bsdf.eval(found.d);
            e.pdf = e.pdf * k.pdf_scale;
            if let Some(cone) = &k.cone {
                e.glossy = V3x8::select(cone.lanes, cone.eval(found.d, found.dist), e.glossy);
                e.pdf = cone.lanes.select(cone.density, e.pdf);
            }
            let mis = (mis_pdf * WORTH).sq();
            let share = |pdf: Fx8| mis / ((mis + pdf.sq()).max(tiny) * (found.pdf * scale).max(tiny));
            // From bodies that have settled no path goes on to look for light.
            let on_body = share(k.settled.select(zero, e.pdf));
            let left = self.not_asked(k, &found);
            let body = V3x8::select(k.settled & !found.at_lamp(), k.uneven(&found, &e), e.diffuse * left);
            let gloss = V3x8::select(k.shines & found.sun, V3x8::zero(), e.glossy * k.told.select(left, Fx8::one()));
            choice.offer(seen, found, k.beta * body * on_body, k.beta * gloss * share(e.pdf));
        };
        let rest_mis = k.first.select(Fx8::one(), rest_share);
        for look in 0..LOOKS {
            let dx = if diagonal { (look ^ (look >> 1)) & 1 } else { look & 1 } as f32;
            let dy = (look >> 1) as f32;
            let place = (u + (-right + dx) * 0.5, v + (-up + dy) * 0.5);
            let turn = (-own + (LOOKS + look) as f32) * (1.0 / LOOKS as f32);
            let found = rest.sample((lamp + turn).fract(), place);
            // `Glow` has asked for lamps already where light came from far.
            let mut seen = lanes & found.pdf.gt(zero) & !(k.far & found.at_lamp());
            if let Some(own) = own_lamp {
                seen = seen & !(found.at_lamp() & found.lamp.eq(own));
            }
            if seen.any() {
                offer_look(found, seen, found.pdf * rest_mis, Fx8::splat(LOOKS as f32));
            }
        }
        if has_sun {
            let (found, sun_share) = lit.sun_look(sun_uv);
            let seen = lanes & found.pdf.gt(zero) & !k.far;
            if seen.any() {
                let sun_mis = k.first.select(Fx8::one(), sun_share);
                offer_look(found, seen, found.pdf * sun_mis, Fx8::one());
            }
        }
        if let Some(u) = spot {
            self.places(k, u, rough, &mut choice);
        }
        let lanes = lanes & choice.sum().gt(zero);
        if !lanes.any() {
            return;
        }
        // Precomputed place caches already average many paths per cell, so one
        // shadow ray per first vertex suffices there.
        let two = two && !matches!(self.errand, Errand::Place(_));
        let first = if two { lanes & k.first } else { Mx8::splat(false) };
        let one = if first.any() {
            let second = (!self.set.exact && !self.r.outlook.is_empty()).then(|| {
                Fx8::from_array(from_fn(|l| {
                    let i = k.idx[l] as usize;
                    unit(combine(p.seed[i] ^ p.index[i].wrapping_mul(0x85eb_ca6b), 0x31c3 + k.wave))
                }))
            });
            let (first_one, other, has_two) = choice.pick_two(chance, second);
            self.ask(p, k, first & has_two, &lit, &other);
            if (lanes & !first).any() { Kept::select(first, &first_one, &choice.pick(chance)) } else { first_one }
        } else {
            choice.pick(chance)
        };
        self.ask(p, k, lanes, &lit, &one);
    }

    /// Request shadow rays for what `lanes` have kept.
    fn ask(&mut self, p: &Paths, k: &Packet, lanes: Mx8, lit: &Lit, kept: &Kept) {
        if !lanes.any() {
            return;
        }
        let (light, looks) = (lit.exact(&kept.looks), &kept.looks);
        // A look may correct what is known, but not turn it around: one that
        // finds what is hardly ever looked for would weigh far too much.
        let most = V3x8::select(k.settled & !looks.at_lamp(), k.known, V3x8::gray(Fx8::splat(f32::INFINITY)));
        let (body_v, gloss_v) = ((kept.body * light).max(-most).min(most), kept.gloss * light);
        let cand = (body_v.abs() + gloss_v).luma().to_array();
        let (mut body, mut gloss) = (body_v.to_lanes(), gloss_v.to_lanes());
        let step = k.exit_step(looks.d, looks.d.dot(k.outward).lt(Fx8::zero()));
        let o = k.at + step;
        let (o, step, d, dist, likely) = (o.to_lanes(), step.to_lanes(), looks.d.to_lanes(), looks.dist.to_array(), looks.likely.to_array());
        // What is asked for in a mirror may be a spark in it.
        let mut shift = [None; LANES];
        if let Some(cone) = &k.cone {
            let sparks = |l: usize| p.is_unmet(k.idx[l] as usize) && p.is_bright(k.idx[l] as usize, gloss[l]);
            if (cone.lanes & lanes).each().any(sparks) {
                let all = cone.shift(looks.d, looks.dist, self.set);
                (cone.lanes & lanes).each().filter(|l| sparks(*l)).for_each(|l| shift[l] = Some(all[l]));
            }
        }
        let rr_allowed = !self.set.exact && p.log.is_none();
        for l in lanes.each() {
            if cand[l] <= 0.0 {
                continue;
            }
            let i = k.idx[l] as usize;
            // On later bounces, skip shadow rays whose unoccluded contribution is
            // small relative to light the path has already collected (including
            // `Bounced` light on settled hits) using unbiased roulette.
            if rr_allowed && !k.first.has(l) && shift[l].is_none() {
                let known = (p.light[Part::Body as usize][i] + p.light[Part::Gloss as usize][i] + p.light[Part::Air as usize][i]).luma();
                if known > 0.0 {
                    let (thresh, q_min) = if k.settled.has(l) {
                        if looks.at_lamp().has(l) { (0.25, 0.125) } else { (0.25, 0.05) }
                    } else {
                        (0.20, 0.15)
                    };
                    let q = (cand[l] * likely[l].clamp(0.01, 1.0).sqrt() / (thresh * known)).clamp(q_min, 1.0);
                    if q < 1.0 {
                        let u = unit(combine(p.seed[i] ^ p.index[i].wrapping_mul(0x517c_c1b7), 0x6b2f + k.wave));
                        if u >= q {
                            continue;
                        }
                        let inv = q.recip();
                        body[l] = body[l] * inv;
                        gloss[l] = gloss[l] * inv;
                    }
                }
            }
            let goal = looks.goal(l);
            // Aim finite shadow rays from the offset origin to the actual target
            // so `step` cannot push the endpoint past a nearby emitting face.
            let (ray_d, ray_dist) = if dist[l].is_finite() {
                let to = d[l] * dist[l] - step[l];
                let len = to.len();
                if len > 0.0 && to.dot(d[l]) > 0.0 { (to / len, len) } else { (d[l], 0.0) }
            } else {
                (d[l], dist[l])
            };
            let sight = Sight::to_light(o[l], ray_d, ray_dist, goal, p.s[i], combine(p.seed[i], p.index[i]));
            let (mut way, mut edge) = (0.0, false);
            if p.log.is_some() {
                way = since(goal, p.way[i], dist[l], p.inside[i].slows(&self.r.matter));
                edge = way != ALWAYS && p.is_unmet(i);
            }
            self.shadows.push(ShadowRay { sight, path: k.idx[l], light: k.parts(p, l, body[l], gloss[l]), way, edge, shift: shift[l] });
        }
    }

    /// Look at a place where the light of lamps is known to fall.
    fn places(&self, k: &Packet, u: (Fx8, Fx8), lanes: Mx8, choice: &mut Choice) {
        let blur = self.softened(k.blur, Fx8::one());
        let asked = self.r.spots.ask(k.at, k.outward, lanes, blur, u);
        let seen = lanes & asked.looks.pdf.gt(Fx8::zero());
        if seen.any() {
            let e = k.bsdf.eval(asked.looks.d);
            let pdf = e.pdf * k.pdf_scale;
            let on_body = asked.share(k.settled.select(Fx8::zero(), pdf));
            let body = V3x8::select(k.settled, k.uneven(&asked.looks, &e), e.diffuse);
            choice.offer(seen, asked.looks, k.beta * body * on_body, k.beta * e.glossy * asked.share(pdf));
        }
    }

    /// Share that is left of what a surface sends on of looks at lights: the
    /// vertex before may have asked this place already.
    #[inline(always)]
    fn not_asked(&self, k: &Packet, found: &Looks) -> Fx8 {
        if self.r.spots.is_empty() {
            return Fx8::one();
        }
        let met = k.found / found.d.dot(k.outward).abs().max(Fx8::splat(1e-6));
        self.r.spots.left(found.lamp, k.at, found.d, found.matte, met)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use em_base::V3;

    /// `pick_two` is unbiased for both balanced and heavy-tailed weights, never
    /// duplicates a slot, and always includes a dominant candidate at unit weight.
    #[test]
    fn pick_two_is_unbiased_and_includes_dominant_light() {
        for weights in [[8.0f32, 0.5, 0.5, 0.5, 0.5], [1.0, 2.0, 3.0, 1.5, 2.5], [5.0, 0.0, 0.0, 0.0, 0.0]] {
            let mut choice = Choice::new();
            for (i, w) in weights.iter().enumerate() {
                let mut looks = Looks::none();
                looks.radiance = V3x8::splat(V3::ONE);
                looks.likely = Fx8::one();
                looks.lamp = Ix8::splat(i as i32);
                let body = V3x8::splat(V3::new(*w, *w * (i + 1) as f32, 0.0));
                choice.offer(Mx8::splat(true), looks, body, V3x8::zero());
            }
            const N: usize = 4096;
            let (mut sum, mut first_hits, mut second_hits) = (V3::ZERO, 0usize, 0usize);
            for k in 0..N {
                let u = Fx8::splat((k as f32 + 0.5) / N as f32);
                let (one, two, has_two) = choice.pick_two(u, None);
                assert!(!has_two.has(0) || one.which.to_array()[0] != two.which.to_array()[0]);
                if one.which.to_array()[0] == 0 {
                    first_hits += 1;
                }
                sum += one.body.lane(0);
                if has_two.has(0) {
                    second_hits += 1;
                    sum += two.body.lane(0);
                }
            }
            let got = sum / N as f32;
            let want = V3::new(weights.iter().sum(), weights.iter().enumerate().map(|(i, w)| w * (i + 1) as f32).sum(), 0.0);
            assert!((got - want).len() < 1e-3 * want.len().max(1.0), "{weights:?}: got {got:?}, want {want:?}");
            if weights[0] * 2.0 > weights.iter().sum::<f32>() {
                assert_eq!(first_hits, N, "dominant candidate must always be included");
            }
            if weights[1..].iter().sum::<f32>() == 0.0 {
                assert_eq!(second_hits, 0, "no second ray when only one candidate has weight");
            }
        }
    }

    /// Cyclic quadrant ordering pairs diagonally opposite quarters for square
    /// lights, while row-major ordering keeps `u` matched at opposite `v` for
    /// polar round lights.
    #[test]
    fn cyclic_quadrants_pair_diagonally() {
        for diagonal in [true, false] {
            let quad = |look: usize| (if diagonal { (look ^ (look >> 1)) & 1 } else { look & 1 } as f32, (look >> 1) as f32);
            let own_of = |right: f32, up: f32| if diagonal { up * 2.0 + (right - up).abs() } else { up * 2.0 + right } as usize;
            for (right, up) in [(0.0f32, 0.0f32), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)] {
                let own = own_of(right, up);
                assert_eq!(quad(own), (right, up));
                let opposite = quad((own + 2) % LOOKS);
                assert_eq!(opposite.0 != right, diagonal);
                assert_ne!(opposite.1, up);
            }
        }
    }

    /// Probabilistic skipping of the second ray in `pick_two` preserves the
    /// exact expectation while reducing second-ray count when one light dominates.
    #[test]
    fn pick_two_probabilistic_second_ray_is_unbiased() {
        let weights = [40.0f32, 0.2, 0.2, 0.2, 0.2];
        let mut choice = Choice::new();
        for (i, w) in weights.iter().enumerate() {
            let mut looks = Looks::none();
            looks.radiance = V3x8::splat(V3::ONE);
            looks.likely = Fx8::one();
            looks.lamp = Ix8::splat(i as i32);
            let body = V3x8::splat(V3::new(*w, *w * (i + 1) as f32, 0.0));
            choice.offer(Mx8::splat(true), looks, body, V3x8::zero());
        }
        const N: usize = 16384;
        let (mut sum, mut second_hits) = (V3::ZERO, 0usize);
        for k in 0..N {
            let u = Fx8::splat(unit(combine(17, k as u32)));
            let u2 = Fx8::splat(unit(combine(53, k as u32)));
            let (one, two, has_two) = choice.pick_two(u, Some(u2));
            sum += one.body.lane(0);
            if has_two.has(0) {
                second_hits += 1;
                sum += two.body.lane(0);
            }
        }
        let got = sum / N as f32;
        let want = V3::new(weights.iter().sum(), weights.iter().enumerate().map(|(i, w)| w * (i + 1) as f32).sum(), 0.0);
        assert!((got - want).len() < 1e-2 * want.len(), "got {got:?}, want {want:?}");
        assert!(second_hits < N / 3, "expected most second rays skipped, got {second_hits}/{N}");
    }
}
